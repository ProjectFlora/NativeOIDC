//! Windows Credential Manager size-limit evaluation for Issue #493.
//!
//! These tests run only on Windows (in CI). They measure the per-credential
//! size limit, show that a realistic state with large tokens exceeds it, and
//! compare the two workarounds the issue asks about: splitting the value
//! across credentials, and a DPAPI-protected file.

#![cfg(windows)]

use std::sync::Arc;

use keyring_state_store_prototype::{
    split::SplitStateStore, windows_dpapi::DpapiFileStore, KeyringStateStore, DEFAULT_SERVICE,
};
use native_oidc::{AuthenticationStateStore, StoreError};

fn credman_store() -> KeyringStateStore {
    KeyringStateStore::new(DEFAULT_SERVICE).expect("Credential Manager opens")
}

/// A realistic serialized state whose ID token alone pushes the JSON past the
/// Credential Manager limit. The tokens are made-up but JWT-shaped.
fn realistic_state(id_token_len: usize) -> String {
    let token = "A".repeat(id_token_len);
    format!(
        r#"{{"id_token":"eyJraWQiOiJ0ZXN0IiwidHlwIjoiSldUIn0.{token}.sig","access_token":"access-{token}","refresh_token":"refresh","expires_in":3600}}"#
    )
}

/// Finds the largest secret length Credential Manager accepts, by binary
/// search over the store's single accept/reject threshold. Returns the largest
/// accepted byte length in `1..=high`, or `None` if even 1 byte is rejected.
async fn measure_limit(store: &KeyringStateStore, key: &str, high: usize) -> Option<usize> {
    let mut accepted = None;
    let mut lo = 1usize;
    let mut hi = high;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let value = "x".repeat(mid);
        match store.save(key, &value).await {
            Ok(()) => {
                accepted = Some(mid);
                lo = mid + 1;
            }
            Err(StoreError::ValueTooLarge) => hi = mid - 1,
            Err(other) => panic!("unexpected error at {mid} bytes: {other:?}"),
        }
    }
    let _ = store.delete(key).await;
    accepted
}

#[tokio::test]
async fn credential_manager_has_a_bounded_per_credential_limit() {
    let store = credman_store();
    let limit = measure_limit(&store, "prototype.size-limit", 6000)
        .await
        .expect("Credential Manager accepts at least a small value");
    // The store validates against CRED_MAX_CREDENTIAL_BLOB_SIZE (2560 bytes).
    // Record the measured value and require it to be a sane bounded limit.
    println!("measured Credential Manager secret limit: {limit} bytes");
    assert!(limit >= 2000, "limit {limit} is implausibly small");
    assert!(limit < 6000, "limit {limit} is not bounded as documented");
    // One byte more must be rejected as too large.
    let value = "x".repeat(limit + 1);
    assert_eq!(
        store.save("prototype.size-limit", &value).await,
        Err(StoreError::ValueTooLarge)
    );
    let _ = store.delete("prototype.size-limit").await;
}

#[tokio::test]
async fn a_realistic_state_exceeds_the_limit_as_one_credential() {
    let store = credman_store();
    let key = "prototype.realistic-single";
    let state = realistic_state(2000);
    assert!(
        state.len() > 2560,
        "the test state must exceed the limit, got {} bytes",
        state.len()
    );
    // A single credential cannot hold it.
    assert_eq!(
        store.save(key, &state).await,
        Err(StoreError::ValueTooLarge)
    );
    let _ = store.delete(key).await;
}

#[tokio::test]
async fn the_split_store_stores_a_realistic_state_above_the_limit() {
    let inner: Arc<dyn AuthenticationStateStore> = Arc::new(credman_store());
    let store = SplitStateStore::new(inner, 2048).expect("the split store constructs");
    let key = "prototype.realistic-split";
    let state = realistic_state(2000);
    store.save(key, &state).await.expect("split save");
    assert_eq!(
        store.load(key).await.expect("split load").as_deref(),
        Some(state.as_str())
    );
    store.delete(key).await.expect("split delete");
    assert_eq!(store.load(key).await.expect("load"), None);
}

#[tokio::test]
async fn the_dpapi_file_store_stores_a_realistic_state_above_the_limit() {
    let dir = std::env::temp_dir().join(format!(
        "native-oidc-dpapi-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let store = DpapiFileStore::new(dir.clone()).expect("the DPAPI store constructs");
    let key = "prototype.realistic-dpapi";
    let state = realistic_state(2000);
    store.save(key, &state).await.expect("DPAPI save");
    assert_eq!(
        store.load(key).await.expect("DPAPI load").as_deref(),
        Some(state.as_str())
    );
    // The file on disk must not contain the plaintext state.
    let on_disk = std::fs::read(store.file_for(key)).expect("the DPAPI file exists");
    let marker = &state.as_bytes()[..state.len().min(64)];
    assert!(
        !on_disk.windows(marker.len()).any(|window| window == marker),
        "the DPAPI file must not contain the plaintext state"
    );
    store.delete(key).await.expect("DPAPI delete");
    assert_eq!(store.load(key).await.expect("load"), None);
    let _ = std::fs::remove_dir_all(&dir);
}
