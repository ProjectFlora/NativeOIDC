import Foundation
import NativeOIDC
#if os(macOS)
import Security
#endif
import XCTest

/// Coverage of the host-supplied authentication state store across the FFI
/// boundary (#490): the lifecycle (save, restore, refresh, re-save, local
/// sign-out), every store error variant, an unexpected host error becoming a
/// store error without leaking the value, the sign-out ordering for an
/// in-flight save, cancelling the calling task while a store callback is
/// suspended, and the Keychain example store including the conformance check.
/// The Keychain tests run on macOS only; the guard at their section explains
/// why.
///
/// The stores below implement the generated `NativeAuthenticationStateStore`
/// protocol as-is, the way a host app does. This package builds in the Swift
/// 6 language mode with strict concurrency checking, so this file is also the
/// verification that the generated API can be implemented under Swift 6
/// without adapter code.
final class StateStoreTests: XCTestCase {
    /// Token state JSON in the shape produced by `FfiAuthenticationState.toJson()`.
    private static let stateJson = #"{"token_response":{"access_token":"access-0","token_type":"Bearer","refresh_token":"refresh-0"}}"#

    /// The token response the scripted transport returns for a refresh.
    fileprivate static let rotatedTokenJson = #"{"access_token":"access-1","token_type":"Bearer","refresh_token":"refresh-1","expires_in":60}"#

#if os(macOS)
    private var keychainServices: [String] = []
#endif

    override func tearDown() {
#if os(macOS)
        // The Keychain entries outlive the store objects: delete every item
        // of each service this test created.
        for service in keychainServices {
            let query: [CFString: Any] = [
                kSecClass: kSecClassGenericPassword,
                kSecAttrService: service,
            ]
            SecItemDelete(query as CFDictionary)
        }
        keychainServices = []
#endif
        super.tearDown()
    }

    // MARK: - Helpers

    private func configuration() throws -> FfiServiceConfiguration {
        try FfiServiceConfiguration(
            authorizationEndpoint: "https://idp.example/authorize",
            tokenEndpoint: "https://idp.example/token"
        )
    }

    private func state() throws -> FfiAuthenticationState {
        try FfiAuthenticationState.fromJson(serialized: Self.stateJson)
    }

#if os(macOS)
    /// Creates a Keychain store with a service name no other test uses, and
    /// records it for the cleanup in `tearDown`.
    private func makeKeychainStore() -> KeychainStateStore {
        let service = "native-oidc-statestore-tests-\(UUID().uuidString)"
        keychainServices.append(service)
        return KeychainStateStore(service: service)
    }
#endif

    /// Runs `body` in a task and returns its result, or fails the test when
    /// it does not complete within `duration`.
    ///
    /// The generated async helpers suspend on a continuation that only Rust
    /// resumes, so a hung call cannot be cancelled: the deadline reports the
    /// failure instead, as the cancellation tests in `NativeOIDCTests` do.
    private func value<T: Sendable>(
        _ duration: Duration,
        _ label: String,
        _ body: @escaping @Sendable () async throws -> T
    ) async throws -> T? {
        let box = ResultBox<T>()
        let task = Task {
            do {
                box.record(.success(try await body()))
            } catch {
                box.record(.failure(error))
            }
        }
        let clock = ContinuousClock()
        let deadline = clock.now + duration
        while box.current == nil {
            if clock.now >= deadline {
                task.cancel()
                XCTFail("\(label) did not complete within \(duration)")
                return nil
            }
            try? await Task.sleep(for: .milliseconds(5))
        }
        return try box.current!.get()
    }

    // MARK: - Lifecycle

    func testSaveRestoreAndMissingEntry() async throws {
        let store = InMemoryHostStore()

        // A missing entry is a normal result, not an error.
        let missing = try await store.load(key: "account")
        XCTAssertNil(missing)
        let noSession = try await restoreStoredSession(store: store, key: "account")
        XCTAssertNil(noSession)

        let session = try await FfiStoredSession.create(store: store, key: "account", state: state())
        XCTAssertTrue(session.hasUnsavedChanges())
        try await session.save()
        XCTAssertFalse(session.hasUnsavedChanges())
        let saved = try await store.load(key: "account")
        XCTAssertNotNil(saved)

        // The state saved after an authorization restores through the store.
        let restored = try await restoreStoredSession(store: store, key: "account")
        XCTAssertNotNil(restored)
        let restoredTokens = try restored?.tokenResponse()
        XCTAssertEqual(restoredTokens?.accessToken, "access-0")
        XCTAssertEqual(restoredTokens?.refreshToken, "refresh-0")
    }

    func testSignOutDeletesTheEntry() async throws {
        let store = InMemoryHostStore()
        let session = try await FfiStoredSession.create(store: store, key: "account", state: state())
        try await session.save()

        try await session.signOut()

        let remaining = try await store.load(key: "account")
        XCTAssertNil(remaining)
        let noSession = try await restoreStoredSession(store: store, key: "account")
        XCTAssertNil(noSession)
        do {
            _ = try session.tokenResponse()
            XCTFail("expected SignedOut after sign-out")
        } catch let error as FfiStoredSessionError {
            guard case .SignedOut = error else {
                XCTFail("expected .SignedOut, got \(error)")
                return
            }
        }
    }

    func testRefreshSavesTheRotatedState() async throws {
        let store = InMemoryHostStore()
        let session = try await FfiStoredSession.create(store: store, key: "account", state: state())
        try await session.save()

        try await session.refresh(
            configuration: configuration(),
            clientId: "c1",
            additionalParameters: [],
            transport: RotatingTransport(),
            cancellation: FfiCancellationHandle()
        )

        // The refresh re-saved the rotated state: no unsaved changes, and
        // the store holds the new tokens.
        XCTAssertFalse(session.hasUnsavedChanges())
        let restored = try await restoreStoredSession(store: store, key: "account")
        let tokens = try restored?.tokenResponse()
        XCTAssertEqual(tokens?.accessToken, "access-1")
        XCTAssertEqual(tokens?.refreshToken, "refresh-1")

        // A re-save after the refresh stores without refreshing again.
        try await session.save()
        XCTAssertFalse(session.hasUnsavedChanges())
    }

    // MARK: - Errors

    func testEachStoreErrorReachesTheCaller() async throws {
        for injected in [
            FfiStoreError.Unavailable,
            .AccessDenied,
            .ValueTooLarge,
            .Other,
        ] {
            let store = InMemoryHostStore()
            let session = try await FfiStoredSession.create(store: store, key: "account", state: state())
            store.fail(with: injected)

            do {
                _ = try await restoreStoredSession(store: store, key: "account")
                XCTFail("expected restore to fail")
                return
            } catch let error as FfiStoredSessionError {
                guard case .Store(let storeError) = error, storeError == injected else {
                    XCTFail("expected .Store(\(injected)), got \(error)")
                    return
                }
            }

            do {
                try await session.save()
                XCTFail("expected save to fail")
                return
            } catch let error as FfiStoredSessionError {
                guard case .Store(let storeError) = error, storeError == injected else {
                    XCTFail("expected .Store(\(injected)), got \(error)")
                    return
                }
            }

            // The refresh itself succeeds, so the failure is the save: the
            // session holds the new tokens and `save` can retry.
            do {
                try await session.refresh(
                    configuration: configuration(),
                    clientId: "c1",
                    additionalParameters: [],
                    transport: RotatingTransport(),
                    cancellation: FfiCancellationHandle()
                )
                XCTFail("expected refresh to fail on the save")
                return
            } catch let error as FfiStoredSessionError {
                guard case .RefreshedButNotSaved(let storeError) = error, storeError == injected else {
                    XCTFail("expected .RefreshedButNotSaved(\(injected)), got \(error)")
                    return
                }
            }
            XCTAssertEqual(try session.tokenResponse().accessToken, "access-1")

            do {
                try await session.signOut()
                XCTFail("expected sign-out to fail on the delete")
                return
            } catch let error as FfiStoredSessionError {
                guard case .Store(let storeError) = error, storeError == injected else {
                    XCTFail("expected .Store(\(injected)), got \(error)")
                    return
                }
            }

            // With the failure cleared, the retry succeeds and deletes.
            store.fail(with: nil)
            try await session.signOut()
            let remaining = try await store.load(key: "account")
            XCTAssertNil(remaining)
        }
    }

    func testUnexpectedHostErrorBecomesOtherWithoutLeakingTheValue() async throws {
        // A host store that throws anything else — a diagnostic error, or
        // `CancellationError` from cooperative cancellation — must surface as
        // `.Store(.Other)` without its message, without crashing, and without
        // the stored value appearing in any error text.
        struct SecretError: Error, CustomStringConvertible {
            let description = "the stored value is secret-refresh-token"
        }
        let hostErrors: [any Error] = [SecretError(), CancellationError()]
        for hostError in hostErrors {
            let store = ThrowingHostStore(error: hostError)
            let session = try await FfiStoredSession.create(store: store, key: "account", state: state())
            do {
                try await session.save()
                XCTFail("expected the host error to surface")
                return
            } catch let error as FfiStoredSessionError {
                guard case .Store(let storeError) = error, storeError == .Other else {
                    XCTFail("expected .Store(.Other), got \(error)")
                    return
                }
                let texts = [
                    error.localizedDescription,
                    String(describing: error),
                    String(reflecting: error),
                    error.debugDescription,
                ]
                for text in texts {
                    XCTAssertFalse(text.contains("secret"), "the error text leaks the host message: \(text)")
                }
            }
        }
    }

    // MARK: - Ordering and cancellation

    func testSignOutWaitsForAnInFlightSaveThenDeletes() async throws {
        // The save is inside the host store when the sign-out starts, so the
        // session must wait for it and delete afterwards: the store ends
        // empty, and a save that finished during the sign-out cannot write
        // the state back.
        let store = GatedSaveStore()
        let session = try await FfiStoredSession.create(store: store, key: "account", state: state())

        let saveTask = Task { try await session.save() }
        // The release runs on every exit path, including a failed wait below,
        // so a save that never enters the store cannot strand the test.
        defer { store.releaseSave() }
        guard await store.waitForSaveToEnter(.seconds(10)) else {
            saveTask.cancel()
            XCTFail("the save never entered the store")
            return
        }

        let signOutTask = Task { try await session.signOut() }
        // Let the sign-out reach the point where it waits for the save.
        try await Task.sleep(for: .milliseconds(300))
        store.releaseSave()

        // The save either completed before the sign-out dropped the state,
        // in which case it succeeded, or it observed the sign-out, in which
        // case it fails with `.SignedOut` after writing. Both are correct;
        // what must hold is that the delete comes last.
        do {
            try await value(.seconds(10), "save during sign-out") {
                try await saveTask.value
            }
        } catch let error as FfiStoredSessionError {
            guard case .SignedOut = error else {
                XCTFail("expected the save to succeed or report .SignedOut, got \(error)")
                return
            }
        }
        do {
            try await value(.seconds(10), "sign-out after save") {
                try await signOutTask.value
            }
        } catch {
            XCTFail("sign-out failed: \(error)")
            return
        }

        let remaining = try await store.load(key: "account")
        XCTAssertNil(remaining, "the deleted entry came back")
        do {
            _ = try session.tokenResponse()
            XCTFail("expected SignedOut after sign-out")
        } catch let error as FfiStoredSessionError {
            guard case .SignedOut = error else {
                XCTFail("expected .SignedOut, got \(error)")
                return
            }
        }
    }

    func testCancellingTheCallingTaskWhileTheStoreCallbackIsSuspended() async throws {
        // The generated async helpers suspend on a continuation that only
        // Rust resumes, so cancelling the calling task does not reach the
        // store callback: the in-flight save runs to completion and the task
        // finishes with its result. What must hold is that the cancellation
        // strands nothing, and that the store and the session end in a
        // consistent state afterwards.
        let store = GatedSaveStore()
        let session = try await FfiStoredSession.create(store: store, key: "account", state: state())

        let task = Task { try await session.save() }
        // The release runs on every exit path, including a failed wait below,
        // so a save that never enters the store fails the test within the
        // deadline instead of waiting forever, and the suspended callback is
        // released either way.
        defer { store.releaseSave() }
        guard await store.waitForSaveToEnter(.seconds(10)) else {
            task.cancel()
            XCTFail("the save never entered the store")
            return
        }

        // Cancel the calling task while the store callback is suspended, then
        // let the callback finish.
        task.cancel()
        store.releaseSave()

        // The task completes within the deadline: the abandoned save is
        // neither stuck nor dropped.
        try await value(.seconds(10), "save after task cancellation") {
            try await task.value
        }

        // The store holds the full saved value, and the session knows the save
        // completed.
        let stored = try await store.load(key: "account")
        XCTAssertNotNil(stored)
        let restored = try await restoreStoredSession(store: store, key: "account")
        XCTAssertNotNil(restored)
        let restoredTokens = try restored?.tokenResponse()
        XCTAssertEqual(restoredTokens?.accessToken, "access-0")
        XCTAssertFalse(session.hasUnsavedChanges())
    }

    // MARK: - Keychain example store

    // The Keychain example store is verified on macOS only. In the iOS
    // simulator test run every Keychain operation this store makes failed
    // (PR #497 CI): a Swift Package test target has no test host app, so the
    // test process carries no app entitlements, which the iOS Keychain
    // requires for the operations a store makes, while the macOS Keychain
    // accepts the same operations in the same test. The store code itself is
    // unchanged and stays covered on macOS here and in the consumer smoke;
    // the iOS simulator Keychain run is recorded as not verified in the PR
    // (#490).
#if os(macOS)
    func testKeychainStorePassesConformance() async throws {
        let store = makeKeychainStore()
        try await checkStateStoreConformance(store: store, keyPrefix: "statestore-tests-")
    }

    func testKeychainStoreLifecycle() async throws {
        let store = makeKeychainStore()
        let session = try await FfiStoredSession.create(store: store, key: "account", state: state())
        try await session.save()

        // The state saved after an authorization restores from the Keychain.
        let restored = try await restoreStoredSession(store: store, key: "account")
        XCTAssertNotNil(restored)
        let restoredTokens = try restored?.tokenResponse()
        XCTAssertEqual(restoredTokens?.accessToken, "access-0")

        // Refresh saves the rotated state over the Keychain entry.
        try await session.refresh(
            configuration: configuration(),
            clientId: "c1",
            additionalParameters: [],
            transport: RotatingTransport(),
            cancellation: FfiCancellationHandle()
        )
        let afterRefresh = try await restoreStoredSession(store: store, key: "account")
        let refreshedTokens = try afterRefresh?.tokenResponse()
        XCTAssertEqual(refreshedTokens?.accessToken, "access-1")

        // Local sign-out deletes the Keychain entry.
        try await session.signOut()
        let remaining = try await store.load(key: "account")
        XCTAssertNil(remaining)
        let noSession = try await restoreStoredSession(store: store, key: "account")
        XCTAssertNil(noSession)
    }

    func testKeychainStoreDelayedCancelledSaveAfterDeleteWritesNothing() async throws {
        // The bridge dispatches each store call as an independent task and,
        // when the caller drops the save future, sets that task's
        // cancellation flag; the delete that follows is dispatched after the
        // drop. A save task that reaches the store only after the delete ran
        // — the interleaving behind the intermittent conformance failure —
        // must not recreate the deleted entry: the cancellation check inside
        // the store's lock throws before the first Keychain mutation.
        let store = makeKeychainStore()
        let gate = OneShotGate()
        let save = Task {
            await gate.wait()
            return try await store.save(key: "account", serializedState: "abandoned")
        }
        // Abandon the save the way the bridge's drop callback does: set the
        // task's cancellation flag while the save has not reached the store.
        save.cancel()

        // The delete runs while the save task is still delayed, and it stays
        // effective on its own.
        try await store.delete(key: "account")

        // The delayed save now reaches the store: it is cancelled, so it
        // throws without mutating anything.
        gate.release()
        do {
            _ = try await save.value
            XCTFail("the cancelled save unexpectedly completed")
        } catch is CancellationError {
            // expected
        }
        let remaining = try await store.load(key: "account")
        XCTAssertNil(remaining, "the delayed cancelled save recreated the deleted entry")
    }
#endif
}

// MARK: - Test helpers

/// A host store that keeps its entries in memory and can be made to fail
/// every call with one of the contract's errors.
private final class InMemoryHostStore: NativeAuthenticationStateStore, @unchecked Sendable {
    private let lock = NSLock()
    private var entries: [String: String] = [:]
    private var injectedError: FfiStoreError?

    func fail(with error: FfiStoreError?) {
        withLock { self.injectedError = error }
    }

    func load(key: String) async throws -> String? {
        try failIfSet()
        return withLock { entries[key] }
    }

    func save(key: String, serializedState: String) async throws {
        try failIfSet()
        withLock { entries[key] = serializedState }
    }

    func delete(key: String) async throws {
        try failIfSet()
        withLock { entries[key] = nil }
    }

    private func failIfSet() throws {
        let error: FfiStoreError? = withLock { injectedError }
        if let error { throw error }
    }

    // NSLock is unavailable from async contexts, so every critical section
    // runs in a synchronous helper.
    private func withLock<T>(_ body: () throws -> T) rethrows -> T {
        lock.lock()
        defer { lock.unlock() }
        return try body()
    }
}

/// A host store whose every call throws the one error it was created with.
private final class ThrowingHostStore: NativeAuthenticationStateStore, @unchecked Sendable {
    private let error: any Error

    init(error: any Error) {
        self.error = error
    }

    func load(key: String) async throws -> String? {
        throw error
    }

    func save(key: String, serializedState: String) async throws {
        throw error
    }

    func delete(key: String) async throws {
        throw error
    }
}

/// A host store whose `save` suspends until the test releases it, so a test
/// can order a sign-out against a save that is already in the store.
private final class GatedSaveStore: NativeAuthenticationStateStore, @unchecked Sendable {
    private let lock = NSLock()
    private var entries: [String: String] = [:]
    /// Set when a save waits inside the store for the release, so
    /// `waitForSaveToEnter` can observe the wait.
    private var saveEntered = false
    /// Resumed by `releaseSave` to let the in-flight save finish.
    private var releaseWaiter: CheckedContinuation<Void, Never>?
    /// Recorded by `releaseSave` under the same lock that registers the
    /// continuation, so a callback that registers after the release still
    /// proceeds: the deferred release on a failed wait can run before the
    /// continuation registers, and without this record that callback would
    /// stay suspended forever.
    private var released = false

    func load(key: String) async throws -> String? {
        withLock { entries[key] }
    }

    func save(key: String, serializedState: String) async throws {
        // Wait until the test lets this save finish, marking the wait so the
        // test can order the sign-out against it and so `waitForSaveToEnter`
        // can observe it. The waiter setup runs in the synchronous
        // continuation closure; the release resumes after the lock is
        // released. A save that registers after the release found `released`
        // recorded resumes immediately instead of waiting for a release that
        // already ran.
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            lock.lock()
            saveEntered = true
            if released {
                lock.unlock()
                continuation.resume()
            } else {
                releaseWaiter = continuation
                lock.unlock()
            }
        }
        withLock { entries[key] = serializedState }
    }

    func delete(key: String) async throws {
        withLock { entries[key] = nil }
    }

    /// Waits until a save is inside the store, waiting for the release, or
    /// until the deadline passes. Returns false when no save entered in time,
    /// so the caller can fail the test instead of waiting forever for a
    /// callback that never arrives.
    func waitForSaveToEnter(_ duration: Duration) async -> Bool {
        let clock = ContinuousClock()
        let deadline = clock.now + duration
        while true {
            // The critical section runs in the synchronous helper: NSLock is
            // unavailable from async contexts directly.
            let entered: Bool = withLock { saveEntered }
            if entered { return true }
            if clock.now >= deadline { return false }
            do {
                try await Task.sleep(for: .milliseconds(5))
            } catch {
                return false
            }
        }
    }

    /// Lets the in-flight save finish, and records the release so a save that
    /// registers its continuation afterwards proceeds immediately.
    func releaseSave() {
        lock.lock()
        released = true
        let waiter = releaseWaiter
        releaseWaiter = nil
        lock.unlock()
        waiter?.resume()
    }

    // NSLock is unavailable from async contexts, so the direct critical
    // sections run in this synchronous helper.
    private func withLock<T>(_ body: () throws -> T) rethrows -> T {
        lock.lock()
        defer { lock.unlock() }
        return try body()
    }
}

/// Returns a rotated token response for every request, like the Rust FFI
/// tests' transport.
private final class RotatingTransport: NativeHttpTransport, @unchecked Sendable {
    func execute(
        request: FfiHttpRequest,
        cancellation: FfiCancellationHandle
    ) async throws -> FfiHttpResponse {
        FfiHttpResponse(
            status: 200,
            headers: [],
            body: Data(StateStoreTests.rotatedTokenJson.utf8)
        )
    }
}

#if os(macOS)
/// The Keychain example store for Apple platforms, based on the persistence
/// code in the Swift guide: generic password items keyed by service and
/// account, with an update-first write so a failed write cannot leave the
/// previous session half-written. A missing entry is a normal `nil`, and any
/// other failure becomes `.Other`, because the Keychain status must not carry
/// the stored value.
private final class KeychainStateStore: NativeAuthenticationStateStore, @unchecked Sendable {
    let service: String

    init(service: String) {
        self.service = service
    }

    // The store contract requires calls for one key to take effect in the
    // order they start: the save's update/add sequence, the deletes, and the
    // reads run under this lock, so a delete that starts while the update has
    // failed and the fallback add has not run takes effect after the add, the
    // add cannot resurrect the deleted state, and a load cannot observe the
    // pre-add state of a save it started after. The Keychain calls are
    // synchronous, so one lock hold covers the whole sequence.
    private let lock = NSLock()

    private func query(for key: String) -> [CFString: Any] {
        [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecAttrAccount: key,
        ]
    }

    func load(key: String) async throws -> String? {
        // The read takes the same lock as the save and the delete, mirroring
        // the example store's gate: a load that starts while a save sits
        // between its failed update and the fallback add waits for the save
        // instead of observing the pre-add state, and cannot read stale state
        // ahead of a queued delete.
        try withLock {
            var query = query(for: key)
            query[kSecReturnData] = true
            query[kSecMatchLimit] = kSecMatchLimitOne
            var item: CFTypeRef?
            let status = SecItemCopyMatching(query as CFDictionary, &item)
            switch status {
            case errSecSuccess:
                guard let data = item as? Data else { throw FfiStoreError.Other }
                return String(decoding: data, as: UTF8.self)
            case errSecItemNotFound:
                return nil
            default:
                throw FfiStoreError.Other
            }
        }
    }

    func save(key: String, serializedState: String) async throws {
        try withLock {
            // When the caller abandons a save, the bridge sets this task's
            // cancellation flag, and the delete that follows is dispatched
            // after the drop. Checking cancellation inside the lock, before
            // the first Keychain mutation, keeps an abandoned save that
            // reaches the store late from recreating the entry the delete
            // already removed — the interleaving behind the intermittent
            // conformance failure. The check sits inside the lock on purpose:
            // outside it, a save could pass the check, queue behind the
            // delete, and mutate after it.
            try Task.checkCancellation()
            var query = query(for: key)
            let update: [CFString: Any] = [kSecValueData: Data(serializedState.utf8)]
            var status = SecItemUpdate(query as CFDictionary, update as CFDictionary)
            if status == errSecItemNotFound {
                query[kSecValueData] = Data(serializedState.utf8)
                status = SecItemAdd(query as CFDictionary, nil)
            }
            guard status == errSecSuccess else { throw FfiStoreError.Other }
        }
    }

    func delete(key: String) async throws {
        try withLock {
            let status = SecItemDelete(query(for: key) as CFDictionary)
            // Deleting a missing entry succeeds, as the contract requires.
            guard status == errSecSuccess || status == errSecItemNotFound else {
                throw FfiStoreError.Other
            }
        }
    }

    // NSLock is unavailable from async contexts, so the synchronous critical
    // sections run in this helper.
    private func withLock<T>(_ body: () throws -> T) rethrows -> T {
        lock.lock()
        defer { lock.unlock() }
        return try body()
    }
}

/// A one-shot gate for the delayed-save test: the save task suspends on
/// `wait()` until `release()` runs, so the test controls when the save reaches
/// the store. Releasing before the wait registers is safe — the latch makes the
/// wait return at once — and the gate ignores cancellation, the way the bridge
/// task ignores it until the store itself checks.
private final class OneShotGate: @unchecked Sendable {
    private let lock = NSLock()
    private var released = false
    private var held: CheckedContinuation<Void, Never>?

    func wait() async {
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            lock.lock()
            if released {
                lock.unlock()
                continuation.resume()
            } else {
                held = continuation
                lock.unlock()
            }
        }
    }

    func release() {
        lock.lock()
        released = true
        let held = self.held
        self.held = nil
        lock.unlock()
        held?.resume()
    }
}
#endif

/// First-wins storage for the completion of an operation the test waits for
/// with a deadline.
private final class ResultBox<T: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private var stored: Result<T, Error>?

    func record(_ result: Result<T, Error>) {
        lock.lock()
        if stored == nil { stored = result }
        lock.unlock()
    }

    var current: Result<T, Error>? {
        lock.lock()
        defer { lock.unlock() }
        return stored
    }
}