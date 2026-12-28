//! Conformance and behavior tests for the prototype stores.
//!
//! The mock-store tests run on every platform and cover the adapter's async
//! ordering, the contract, and the split workaround. The real-store tests run
//! only on the platform whose store they use (macOS Keychain here, Windows
//! Credential Manager in CI).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use keyring_core::CredentialStore;
use keyring_state_store_prototype::{split::SplitStateStore, KeyringStateStore, DEFAULT_SERVICE};
use native_oidc::{check_state_store_conformance, AuthenticationStateStore, StoreError};

fn mock_store() -> Arc<CredentialStore> {
    keyring_core::mock::Store::new().expect("the mock store constructs")
}

fn keyring_store() -> KeyringStateStore {
    KeyringStateStore::with_store(mock_store(), DEFAULT_SERVICE)
        .expect("the keyring adapter constructs over the mock store")
}

#[tokio::test]
async fn the_keyring_adapter_over_the_mock_store_conforms() {
    let store = keyring_store();
    assert_eq!(
        check_state_store_conformance(&store, "prototype.mock").await,
        Ok(())
    );
}

#[tokio::test]
async fn the_split_store_over_the_mock_store_conforms() {
    let inner: Arc<dyn AuthenticationStateStore> = Arc::new(keyring_store());
    let store = SplitStateStore::new(inner, 2048).expect("the split store constructs");
    assert_eq!(
        check_state_store_conformance(&store, "prototype.split").await,
        Ok(())
    );
}

#[tokio::test]
async fn the_split_store_round_trips_values_above_any_single_chunk() {
    let inner: Arc<dyn AuthenticationStateStore> = Arc::new(keyring_store());
    let store = SplitStateStore::new(inner, 64).expect("the split store constructs");
    // Well above the chunk size, with multi-byte characters so that the
    // chunking has to respect UTF-8 boundaries.
    let value = format!("{} {}", "認証状態トークン".repeat(200), "x".repeat(5000));
    store.save("state", &value).await.expect("save");
    assert_eq!(
        store.load("state").await.expect("load").as_deref(),
        Some(value.as_str())
    );
    store.delete("state").await.expect("delete");
    assert_eq!(store.load("state").await.expect("load"), None);
}

/// An inner store whose saves can be made to fail on demand, to drive the
/// split store's "a failed save keeps the previous value readable" behavior.
struct FlakyInner {
    entries: Mutex<HashMap<String, String>>,
    fail_saves: AtomicBool,
}

#[async_trait::async_trait]
impl AuthenticationStateStore for FlakyInner {
    async fn load(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(self.entries.lock().unwrap().get(key).cloned())
    }
    async fn save(&self, key: &str, value: &str) -> Result<(), StoreError> {
        if self.fail_saves.load(Ordering::SeqCst) {
            return Err(StoreError::Unavailable);
        }
        self.entries
            .lock()
            .unwrap()
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }
    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        self.entries.lock().unwrap().remove(key);
        Ok(())
    }
}

#[tokio::test]
async fn the_split_store_keeps_the_previous_value_when_a_save_fails() {
    let inner = Arc::new(FlakyInner {
        entries: Mutex::new(HashMap::new()),
        fail_saves: AtomicBool::new(false),
    });
    let inner_clone: Arc<FlakyInner> = Arc::clone(&inner);
    let inner_dyn: Arc<dyn AuthenticationStateStore> = inner_clone;
    let store = SplitStateStore::new(inner_dyn, 64).expect("the split store constructs");

    store
        .save("state", "first")
        .await
        .expect("the first save succeeds");
    assert_eq!(
        store.load("state").await.expect("load").as_deref(),
        Some("first")
    );

    inner.fail_saves.store(true, Ordering::SeqCst);
    let failed = store
        .save("state", &"second".repeat(200))
        .await
        .expect_err("the chunked save must fail while the inner store rejects saves");
    assert_eq!(failed, StoreError::Unavailable);

    // The meta entry still names the "first" generation, so the previous value
    // stays readable.
    assert_eq!(
        store.load("state").await.expect("load").as_deref(),
        Some("first")
    );
}

/// The gate state of [`GatedBlockingInner`]: `Pending` until the gated save's
/// blocking task starts, `Entered` when it waits for the release, `Released`
/// when the test lets it finish. Saves after the release pass through.
#[derive(PartialEq)]
enum GateState {
    Pending,
    Entered,
    Released,
}

/// How long the gated blocking task waits for the release before proceeding
/// anyway. The bound exists so that a test which fails before releasing still
/// lets the task finish and the runtime tear down.
const GATE_TIMEOUT: Duration = Duration::from_secs(15);

/// An inner store that mirrors the prototype adapter's ordering and holds one
/// write at metadata publication until the test releases it.
///
/// Like `run_ordered` in `src/lib.rs`, every operation acquires one ordering
/// mutex in the async context and moves the owned guard into its blocking
/// task: an operation keeps its place until its work finishes even when the
/// caller drops its future, and a later operation waits behind it. The gated
/// save's task holds the ordering mutex while it waits for the release, so
/// the gate sits under the actual ordering path. The `waiting` counter lets a
/// test observe an operation queued behind the gated write.
struct GatedBlockingInner {
    entries: Arc<Mutex<HashMap<String, String>>>,
    /// The key whose second save is gated (the split store's meta entry).
    gated_key: String,
    /// How many saves of the gated key arrived.
    gated_count: AtomicUsize,
    gate: Arc<Mutex<GateState>>,
    released: Arc<Condvar>,
    /// The ordering mutex, held as the prototype adapter holds it.
    lock: Arc<tokio::sync::Mutex<()>>,
    /// Operations waiting for the ordering mutex.
    waiting: AtomicUsize,
}

impl GatedBlockingInner {
    fn new(gated_key: &str) -> Self {
        Self {
            entries: Arc::new(Mutex::new(HashMap::new())),
            gated_key: gated_key.to_owned(),
            gated_count: AtomicUsize::new(0),
            gate: Arc::new(Mutex::new(GateState::Pending)),
            released: Arc::new(Condvar::new()),
            lock: Arc::new(tokio::sync::Mutex::new(())),
            waiting: AtomicUsize::new(0),
        }
    }

    /// Whether the gated save's blocking task has started and waits for the
    /// release.
    fn has_entered(&self) -> bool {
        *self.gate.lock().expect("the gate locks") != GateState::Pending
    }

    /// The current value of an entry, for the test's polling.
    fn value(&self, key: &str) -> Option<String> {
        self.entries
            .lock()
            .expect("the entries lock")
            .get(key)
            .cloned()
    }

    /// How many operations wait for the ordering mutex, so a test can observe
    /// a follow-up queued behind the gated write.
    fn waiting(&self) -> usize {
        self.waiting.load(Ordering::SeqCst)
    }

    /// Lets the gated blocking task finish its write.
    fn release(&self) {
        let mut gate = self.gate.lock().expect("the gate locks");
        *gate = GateState::Released;
        self.released.notify_all();
    }

    /// Mirrors `run_ordered` in `src/lib.rs`: the operation acquires the
    /// ordering mutex in the async context, the owned guard moves into the
    /// blocking task, and the work runs there. The operation keeps its place
    /// in the ordering until the work finishes, even when the caller drops
    /// its future.
    async fn ordered<R>(
        &self,
        work: impl FnOnce() -> Result<R, StoreError> + Send + 'static,
    ) -> Result<R, StoreError>
    where
        R: Send + 'static,
    {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let guard = Arc::clone(&self.lock).lock_owned().await;
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        let handle = tokio::task::spawn_blocking(move || {
            let _guard = guard;
            work()
        });
        handle.await.map_err(|_| StoreError::Other)?
    }
}

#[async_trait::async_trait]
impl AuthenticationStateStore for GatedBlockingInner {
    async fn load(&self, key: &str) -> Result<Option<String>, StoreError> {
        let entries = Arc::clone(&self.entries);
        let key = key.to_owned();
        self.ordered(move || Ok(entries.lock().expect("the entries lock").get(&key).cloned()))
            .await
    }
    async fn save(&self, key: &str, value: &str) -> Result<(), StoreError> {
        let gated = key == self.gated_key;
        // Only the second save of the gated key blocks, so the first save can
        // complete normally before the test abandons the second one.
        let block = gated && self.gated_count.fetch_add(1, Ordering::SeqCst) == 1;
        let entries = Arc::clone(&self.entries);
        let value = value.to_owned();
        let key = key.to_owned();
        let gate = if block {
            Some((Arc::clone(&self.gate), Arc::clone(&self.released)))
        } else {
            None
        };
        // Like the prototype adapter: the work runs on a blocking task that
        // holds the ordering mutex, so dropping the caller cannot stop the
        // task once it is queued, and a later operation waits behind it.
        self.ordered(move || {
            if let Some((gate, released)) = gate {
                let mut state = gate.lock().expect("the gate locks");
                *state = GateState::Entered;
                let deadline = Instant::now() + GATE_TIMEOUT;
                while *state != GateState::Released && Instant::now() < deadline {
                    state = released
                        .wait_timeout(state, Duration::from_millis(50))
                        .expect("the gate wait")
                        .0;
                }
            }
            entries.lock().expect("the entries lock").insert(key, value);
            Ok(())
        })
        .await
    }
    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        let entries = Arc::clone(&self.entries);
        let key = key.to_owned();
        self.ordered(move || {
            entries.lock().expect("the entries lock").remove(&key);
            Ok(())
        })
        .await
    }
}

/// Polls `pred` until it holds, failing the test after 10 seconds.
async fn wait_for(what: &str, mut pred: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !pred() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The commit boundary of an abandoned save: once the split store's meta
/// write is submitted to the inner store's blocking pool, dropping the caller
/// does not stop it — `spawn_blocking` runs the task even when the caller was
/// cancelled, so the new generation commits, a later load reads it, and a
/// delete still removes it. The contract allows this ("operations take effect
/// in the order they started"); a save abandoned before its meta write is
/// submitted never commits, which the first-chunk failure test above covers.
#[tokio::test]
async fn an_abandoned_save_commits_when_its_meta_write_started() {
    // The split store writes its meta entry as "state#meta".
    let inner = Arc::new(GatedBlockingInner::new("state#meta"));
    let inner_dyn: Arc<dyn AuthenticationStateStore> = inner.clone();
    let store = Arc::new(SplitStateStore::new(inner_dyn, 64).expect("the split store constructs"));

    store
        .save("state", "first")
        .await
        .expect("the first save succeeds");
    assert_eq!(
        store.load("state").await.expect("load").as_deref(),
        Some("first")
    );
    let first_meta = inner
        .value("state#meta")
        .expect("the first save wrote the meta entry");

    // Start the replacement and abandon the caller once the meta write has
    // entered the blocking task, gated and holding the ordering mutex.
    let big = "x".repeat(5000);
    let big_for_caller = big.clone();
    let store_for_caller = Arc::clone(&store);
    let caller = tokio::spawn(async move {
        let _ = store_for_caller.save("state", &big_for_caller).await;
    });
    wait_for("the gated meta write to start", || inner.has_entered()).await;
    caller.abort();
    let join = caller
        .await
        .expect_err("the aborted caller must not complete");
    assert!(join.is_cancelled(), "the caller must be cancelled");

    // The abandoned write completes anyway and commits its generation: the
    // meta entry moves to the abandoned save's tag.
    inner.release();
    wait_for("the abandoned meta write to land", || {
        inner.value("state#meta").as_deref() != Some(first_meta.as_str())
    })
    .await;
    // The caller is gone, so the split store's lock is free: a later load
    // reads the committed generation, and a delete still removes it.
    assert_eq!(
        store.load("state").await.expect("load").as_deref(),
        Some(big.as_str())
    );
    store.delete("state").await.expect("delete");
    assert_eq!(store.load("state").await.expect("load"), None);
}

/// A follow-up issued while an abandoned save's meta write is gated is
/// ordered behind it: the gated task holds the ordering mutex, so the
/// follow-up's operations wait for the write to finish before they take
/// effect. The delete then reads the committed generation and removes it —
/// the entry does not resurrect. Without the ordering, the delete could run
/// against the previous generation while the gated write is still in flight,
/// and the committed generation would survive the delete.
#[tokio::test]
async fn a_followup_started_during_a_gated_meta_write_is_ordered_behind_it() {
    let inner = Arc::new(GatedBlockingInner::new("state#meta"));
    let inner_dyn: Arc<dyn AuthenticationStateStore> = inner.clone();
    let store = Arc::new(SplitStateStore::new(inner_dyn, 64).expect("the split store constructs"));

    store
        .save("state", "first")
        .await
        .expect("the first save succeeds");

    // Start the replacement and abandon the caller once its meta write is
    // gated inside the blocking task, holding the ordering mutex.
    let store_for_caller = Arc::clone(&store);
    let caller = tokio::spawn(async move {
        let _ = store_for_caller.save("state", &"x".repeat(5000)).await;
    });
    wait_for("the gated meta write to start", || inner.has_entered()).await;
    caller.abort();
    let join = caller
        .await
        .expect_err("the aborted caller must not complete");
    assert!(join.is_cancelled(), "the caller must be cancelled");

    // Start a delete while the write is still gated, and wait until it
    // queues behind the ordering mutex the gated task holds.
    let store_for_followup = Arc::clone(&store);
    let followup = tokio::spawn(async move { store_for_followup.delete("state").await });
    wait_for("the follow-up to queue behind the gated write", || {
        inner.waiting() >= 1
    })
    .await;

    // Release the gate: the abandoned write commits its generation, then the
    // follow-up's delete proceeds against the committed generation.
    inner.release();
    followup
        .await
        .expect("the follow-up task completes")
        .expect("the follow-up delete succeeds");

    // The delete removed the committed generation: the entry is gone and
    // does not resurrect.
    assert_eq!(store.load("state").await.expect("load"), None);
}

#[tokio::test]
#[cfg(target_os = "macos")]
async fn the_macos_keychain_store_conforms() {
    let store = KeyringStateStore::new(DEFAULT_SERVICE).expect("the login keychain opens");
    // The check writes made-up values under its own prefix and deletes them,
    // also after a failed check.
    assert_eq!(
        check_state_store_conformance(&store, "prototype.keychain").await,
        Ok(())
    );
}

#[tokio::test]
#[cfg(windows)]
async fn the_windows_credential_manager_store_conforms() {
    let store = KeyringStateStore::new(DEFAULT_SERVICE).expect("Credential Manager opens");
    assert_eq!(
        check_state_store_conformance(&store, "prototype.credman").await,
        Ok(())
    );
}
