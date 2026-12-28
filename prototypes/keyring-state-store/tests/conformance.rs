//! Conformance and behavior tests for the prototype stores.
//!
//! The mock-store tests run on every platform and cover the contract and the
//! split workaround. The real-store tests run only on the platform whose
//! store they use (macOS Keychain here, Windows Credential Manager in CI).
//! The ordering tests over a gated inner store live in the crate's
//! `ordering_tests` module, so that they exercise the production ordering
//! helper.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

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
