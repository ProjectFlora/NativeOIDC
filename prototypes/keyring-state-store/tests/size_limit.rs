//! Windows Credential Manager size-limit evaluation for Issue #493.
//!
//! The Credential Manager tests run only on Windows (in CI). They measure the
//! per-credential size limit, show that a realistic state with large tokens
//! exceeds it, and compare the two workarounds the issue asks about: splitting
//! the value across credentials, and a DPAPI-protected file.
//!
//! The fixture is the shape the library persists: the serialized JSON of an
//! `AuthenticationState`, as `StoredSession` writes it, with substantial
//! access, refresh, and ID tokens as Issue #493 asks. The mock-store test
//! below runs on every platform and checks the fixture's shape and size.

use std::sync::Arc;

#[cfg(windows)]
use keyring_state_store_prototype::windows_dpapi::DpapiFileStore;
use keyring_state_store_prototype::{split::SplitStateStore, KeyringStateStore, DEFAULT_SERVICE};
#[cfg(windows)]
use native_oidc::StoreError;
use native_oidc::{AuthenticationState, AuthenticationStateStore, TokenResponse};

/// Builds the serialized state shape `StoredSession` persists: an
/// [`AuthenticationState`] whose access, refresh, and ID tokens are each
/// substantial (Issue #493 asks for large values of all three), so the JSON
/// exceeds the Credential Manager limit. The tokens are made-up but
/// JWT-shaped.
fn realistic_state() -> String {
    let token = "A".repeat(2000);
    let token_response = TokenResponse {
        access_token: format!("access-{token}"),
        token_type: "Bearer".to_owned(),
        expires_in: Some(3600),
        refresh_token: Some(format!("refresh-{token}")),
        scope: Some("openid profile".to_owned()),
        id_token: Some(format!("eyJraWQiOiJ0ZXN0IiwidHlwIjoiSldUIn0.{token}.sig")),
        additional_parameters: Default::default(),
    };
    let state = AuthenticationState::new(token_response).expect("the fixture state constructs");
    serde_json::to_string(&state).expect("the fixture serializes")
}

#[cfg(windows)]
fn credman_store() -> KeyringStateStore {
    KeyringStateStore::new(DEFAULT_SERVICE).expect("Credential Manager opens")
}

/// Finds the largest secret length Credential Manager accepts, by binary
/// search over the store's single accept/reject threshold. Returns the largest
/// accepted byte length in `1..=high`, or `None` if even 1 byte is rejected.
#[cfg(windows)]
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

/// Runs on every platform over the mock store: the fixture is the JSON the
/// library persists (nested under `token_response`, not flat), it exceeds the
/// documented Credential Manager limit, and it round-trips through the
/// chunking workaround.
#[tokio::test]
async fn the_realistic_fixture_is_the_persisted_state_shape_above_the_limit() {
    let state = realistic_state();
    assert!(
        state.len() > 2560,
        "the fixture must exceed the limit, got {} bytes",
        state.len()
    );
    let value: serde_json::Value = serde_json::from_str(&state).expect("the fixture is JSON");
    for field in ["access_token", "refresh_token", "id_token"] {
        assert!(
            value["token_response"][field].is_string(),
            "the fixture must nest {field} under token_response"
        );
    }
    let store = KeyringStateStore::with_store(
        keyring_core::mock::Store::new().expect("the mock store constructs"),
        DEFAULT_SERVICE,
    )
    .expect("the keyring adapter constructs over the mock store");
    let inner: Arc<dyn AuthenticationStateStore> = Arc::new(store);
    let split = SplitStateStore::new(inner, 2048).expect("the split store constructs");
    split
        .save("prototype.fixture", &state)
        .await
        .expect("split save");
    assert_eq!(
        split
            .load("prototype.fixture")
            .await
            .expect("split load")
            .as_deref(),
        Some(state.as_str())
    );
    split
        .delete("prototype.fixture")
        .await
        .expect("split delete");
}

#[tokio::test]
#[cfg(windows)]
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
#[cfg(windows)]
async fn a_realistic_state_exceeds_the_limit_as_one_credential() {
    let store = credman_store();
    let key = "prototype.realistic-single";
    let state = realistic_state();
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
#[cfg(windows)]
async fn the_split_store_stores_a_realistic_state_above_the_limit() {
    let inner: Arc<dyn AuthenticationStateStore> = Arc::new(credman_store());
    let store = SplitStateStore::new(inner, 2048).expect("the split store constructs");
    let key = "prototype.realistic-split";
    let state = realistic_state();
    store.save(key, &state).await.expect("split save");
    assert_eq!(
        store.load(key).await.expect("split load").as_deref(),
        Some(state.as_str())
    );
    store.delete(key).await.expect("split delete");
    assert_eq!(store.load(key).await.expect("load"), None);
}

#[tokio::test]
#[cfg(windows)]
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
    let state = realistic_state();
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
