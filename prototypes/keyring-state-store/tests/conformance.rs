//! Conformance and behavior tests for the prototype stores.
//!
//! The mock-store tests run on every platform and cover the adapter's async
//! ordering, the contract, and the split workaround. The real-store tests run
//! only on the platform whose store they use (macOS Keychain here, Windows
//! Credential Manager in CI).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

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

/// An inner store that runs each save on a blocking task, like the prototype's
/// adapter, and holds the second save of one key until the test releases it.
/// It models the commit boundary of an abandoned save: once the write has
/// entered the blocking task, dropping the caller cannot stop it.
struct GatedBlockingInner {
    entries: Arc<Mutex<HashMap<String, String>>>,
    /// The key whose second save is gated (the split store's meta entry).
    gated_key: String,
    /// How many saves of the gated key arrived.
    gated_count: AtomicUsize,
    gate: Arc<Mutex<GateState>>,
    released: Arc<Condvar>,
}

impl GatedBlockingInner {
    fn new(gated_key: &str) -> Self {
        Self {
            entries: Arc::new(Mutex::new(HashMap::new())),
            gated_key: gated_key.to_owned(),
            gated_count: AtomicUsize::new(0),
            gate: Arc::new(Mutex::new(GateState::Pending)),
            released: Arc::new(Condvar::new()),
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

    /// Lets the gated blocking task finish its write.
    fn release(&self) {
        let mut gate = self.gate.lock().expect("the gate locks");
        *gate = GateState::Released;
        self.released.notify_all();
    }
}

#[async_trait::async_trait]
impl AuthenticationStateStore for GatedBlockingInner {
    async fn load(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .entries
            .lock()
            .expect("the entries lock")
            .get(key)
            .cloned())
    }
    async fn save(&self, key: &str, value: &str) -> Result<(), StoreError> {
        let gated = key == self.gated_key;
        // Only the second save of the gated key blocks, so the first save can
        // complete normally before the test abandons the second one.
        let block = gated && self.gated_count.fetch_add(1, Ordering::SeqCst) == 1;
        let entries = Arc::clone(&self.entries);
        let gate = if block {
            Some((Arc::clone(&self.gate), Arc::clone(&self.released)))
        } else {
            None
        };
        let value = value.to_owned();
        let key = key.to_owned();
        // Like the prototype adapter: the work runs on a blocking task, so
        // dropping this future cannot stop the task once it started.
        let handle = tokio::task::spawn_blocking(move || {
            if let Some((gate, released)) = gate {
                let mut state = gate.lock().expect("the gate locks");
                *state = GateState::Entered;
                while *state != GateState::Released {
                    state = released.wait(state).expect("the gate wait");
                }
            }
            entries.lock().expect("the entries lock").insert(key, value);
            Ok(())
        });
        handle.await.map_err(|_| StoreError::Other)?
    }
    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        self.entries.lock().expect("the entries lock").remove(key);
        Ok(())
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

/// The commit boundary of an abandoned save: once the split store's meta write
/// has entered the inner store's blocking task, dropping the caller does not
/// stop it — the new generation commits, a later load reads it, and a delete
/// still removes it. The contract allows this ("operations take effect in the
/// order they started"); a save abandoned before its meta write starts never
/// commits, which the first-chunk failure test above covers.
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
    // entered the blocking task.
    let big = "x".repeat(5000);
    let big_for_caller = big.clone();
    let store_for_caller = Arc::clone(&store);
    let caller = tokio::spawn(async move {
        let _ = store_for_caller.save("state", &big_for_caller).await;
    });
    wait_for("the gated meta write to start", || inner.has_entered()).await;
    caller.abort();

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
