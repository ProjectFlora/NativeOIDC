//! A prototype [`AuthenticationStateStore`] on top of the keyring-core
//! ecosystem, for the evaluation in Issue #493.
//!
//! This crate is a prototype, not a product: it is not published, no
//! NativeOIDC package depends on it, and the store contract it implements
//! puts security responsibilities on the host (protected storage, no values
//! in logs). It exists to answer, with real platform stores, whether an
//! official optional state store built on keyring-core is practical.
//!
//! # What it provides
//!
//! - [`KeyringStateStore`]: the platform credential store (macOS Keychain,
//!   iOS Protected Data, Windows Credential Manager, Android Keystore-backed
//!   `SharedPreferences`), selected at compile time, behind the
//!   [`AuthenticationStateStore`] trait.
//! - [`map_keyring_error`]: how keyring-core errors map to [`StoreError`],
//!   without ever carrying a stored value.
//! - [`split::SplitStateStore`]: a platform-independent chunking wrapper that
//!   stores one value across several entries, as a workaround for the Windows
//!   Credential Manager size limit.
//! - [`windows_dpapi::DpapiFileStore`]: a Windows-only store that keeps the
//!   value in a DPAPI-protected file, the other workaround the issue asks to
//!   compare.
//!
//! # Ordering
//!
//! keyring-core calls are synchronous. [`KeyringStateStore`] runs each
//! operation on the Tokio blocking pool while holding one `tokio::sync::Mutex`
//! whose owned guard moves into the blocking task, so operations on one store
//! take effect in the order they started, even when the caller abandons a call
//! by dropping its future. Each store instance owns its own mutex, so the
//! ordering is per instance: two instances addressing the same entry do not
//! share the gate. A production adapter could shard the lock per key, and
//! would need cross-instance coordination if it allows several instances over
//! one entry.

#![warn(missing_docs)]

use std::sync::Arc;

use async_trait::async_trait;
use keyring_core::{CredentialStore, Entry, Error as KeyringError};
use native_oidc::{AuthenticationStateStore, StoreError};
use tokio::sync::Mutex;

#[cfg(test)]
mod ordering_tests;
pub mod split;
#[cfg(windows)]
pub mod windows_dpapi;

/// The default keyring service name for prototype entries.
///
/// The host's opaque `key` becomes the entry's `user`; the service separates
/// prototype entries from other users of the same credential store.
pub const DEFAULT_SERVICE: &str = "native-oidc-prototype";

/// An [`AuthenticationStateStore`] backed by a keyring-core credential store.
///
/// Construct it with [`KeyringStateStore::new`] for the platform's OS
/// credential store, or with [`KeyringStateStore::with_store`] for any store
/// that implements keyring-core's `CredentialStoreApi` (tests use the mock
/// store this way).
pub struct KeyringStateStore {
    store: Arc<CredentialStore>,
    service: String,
    /// Serializes every operation of this instance so that they take effect in
    /// the order they started. Owned via `Arc` so the guard can move into a
    /// blocking task (`Mutex::lock_owned`).
    lock: Arc<Mutex<()>>,
}

impl KeyringStateStore {
    /// Creates a store over the platform's OS credential store.
    ///
    /// - macOS: the login keychain (`apple-native-keyring-store`, `keychain`)
    /// - iOS: Protected Data (`apple-native-keyring-store`, `protected`)
    /// - Windows: Credential Manager (`windows-native-keyring-store`)
    /// - Android: Keystore-encrypted `SharedPreferences`
    ///   (`android-native-keyring-store`); needs an initialized Android
    ///   context, as that crate documents.
    ///
    /// Other platforms have no OS credential store in this prototype and
    /// return [`KeyringError::NotSupportedByStore`].
    pub fn new(service: &str) -> Result<Self, KeyringError> {
        Self::with_store(platform_store()?, service)
    }

    /// Creates a store over an existing keyring-core credential store.
    pub fn with_store(store: Arc<CredentialStore>, service: &str) -> Result<Self, KeyringError> {
        Ok(Self {
            store,
            service: service.to_owned(),
            lock: Arc::new(Mutex::new(())),
        })
    }

    /// The underlying credential store, for diagnostics that do not touch
    /// stored values.
    pub fn store(&self) -> &Arc<CredentialStore> {
        &self.store
    }

    /// The service name this store writes entries under.
    pub fn service(&self) -> &str {
        &self.service
    }
}

#[async_trait]
impl AuthenticationStateStore for KeyringStateStore {
    async fn load(&self, key: &str) -> Result<Option<String>, StoreError> {
        let store = Arc::clone(&self.store);
        let service = self.service.clone();
        let key = key.to_owned();
        run_ordered(&self.lock, move || {
            let entry = Entry::new_in_store(&store, &service, &key).map_err(map_keyring_error)?;
            match entry.get_secret() {
                Ok(bytes) => String::from_utf8(bytes)
                    .map(Some)
                    .map_err(|_| StoreError::Other),
                // A missing entry is a normal result, not an error.
                Err(KeyringError::NoEntry) => Ok(None),
                Err(error) => Err(map_keyring_error(error)),
            }
        })
        .await
    }

    async fn save(&self, key: &str, serialized_state: &str) -> Result<(), StoreError> {
        let store = Arc::clone(&self.store);
        let service = self.service.clone();
        let key = key.to_owned();
        let value = serialized_state.to_owned();
        run_ordered(&self.lock, move || {
            let entry = Entry::new_in_store(&store, &service, &key).map_err(map_keyring_error)?;
            // The platform stores validate the secret before writing, so a
            // rejected value leaves the existing entry unchanged.
            entry
                .set_secret(value.as_bytes())
                .map_err(map_keyring_error)
        })
        .await
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        let store = Arc::clone(&self.store);
        let service = self.service.clone();
        let key = key.to_owned();
        run_ordered(&self.lock, move || {
            let entry = Entry::new_in_store(&store, &service, &key).map_err(map_keyring_error)?;
            match entry.delete_credential() {
                // Deleting a missing entry succeeds.
                Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
                Err(error) => Err(map_keyring_error(error)),
            }
        })
        .await
    }
}

/// Runs `work` on the Tokio blocking pool while holding `lock`.
///
/// The owned lock guard moves into the blocking task, so the operation holds
/// its place in the queue until it completes, even when the caller abandons
/// the future: an abandoned save still finishes its write before a later
/// operation on the same store can start. A future dropped before it acquires
/// the lock never starts its operation, which the contract also allows. The
/// commit boundary is submission to the blocking pool: once `spawn_blocking`
/// has queued the task, dropping the caller cannot stop the work — the task
/// runs even when the caller was cancelled before the task started, so the
/// write still completes and is visible to later operations. The contract
/// allows this.
pub(crate) async fn run_ordered<F, R>(lock: &Arc<Mutex<()>>, work: F) -> Result<R, StoreError>
where
    F: FnOnce() -> Result<R, StoreError> + Send + 'static,
    R: Send + 'static,
{
    let guard = Arc::clone(lock).lock_owned().await;
    let handle = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        work()
    });
    handle.await.map_err(|_| StoreError::Other)?
}

/// Maps a keyring-core error to a [`StoreError`].
///
/// The mapping never carries a stored value: [`StoreError`] carries no message
/// by design, and the keyring-core variants that hold data (`BadEncoding`,
/// `BadDataFormat`) map to [`StoreError::Other`] without reading the data.
/// [`KeyringError::NoEntry`] is handled at the call sites (a missing entry is
/// `None` on load and success on delete); if one reaches this function it maps
/// to [`StoreError::Other`].
pub fn map_keyring_error(error: KeyringError) -> StoreError {
    match error {
        KeyringError::TooLong(..) => StoreError::ValueTooLarge,
        KeyringError::NoStorageAccess(_) => StoreError::Unavailable,
        _ => StoreError::Other,
    }
}

/// The platform's OS credential store, for [`KeyringStateStore::new`].
#[cfg(target_os = "macos")]
fn platform_store() -> Result<Arc<CredentialStore>, KeyringError> {
    let store = apple_native_keyring_store::keychain::Store::new()?;
    Ok(store)
}

/// The platform's OS credential store, for [`KeyringStateStore::new`].
#[cfg(target_os = "ios")]
fn platform_store() -> Result<Arc<CredentialStore>, KeyringError> {
    let store = apple_native_keyring_store::protected::Store::new()?;
    Ok(store)
}

/// The platform's OS credential store, for [`KeyringStateStore::new`].
#[cfg(windows)]
fn platform_store() -> Result<Arc<CredentialStore>, KeyringError> {
    let store = windows_native_keyring_store::Store::new()?;
    Ok(store)
}

/// The platform's OS credential store, for [`KeyringStateStore::new`].
#[cfg(target_os = "android")]
fn platform_store() -> Result<Arc<CredentialStore>, KeyringError> {
    let store = android_native_keyring_store::Store::new()?;
    Ok(store)
}

/// The platform's OS credential store, for [`KeyringStateStore::new`].
#[cfg(not(any(target_os = "macos", target_os = "ios", windows, target_os = "android")))]
fn platform_store() -> Result<Arc<CredentialStore>, KeyringError> {
    Err(KeyringError::NotSupportedByStore(
        "no OS credential store in this prototype for this platform".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every variant this prototype can see maps to a `StoreError` that
    /// carries no value. `NoEntry` is mapped at the call sites; here it must
    /// still not panic and must not carry data.
    #[test]
    fn keyring_errors_map_without_values() {
        assert_eq!(
            map_keyring_error(KeyringError::TooLong("secret".into(), 1)),
            StoreError::ValueTooLarge
        );
        assert_eq!(
            map_keyring_error(KeyringError::NoStorageAccess(Box::new(
                std::io::Error::other("locked")
            ))),
            StoreError::Unavailable
        );
        for error in [
            KeyringError::NoEntry,
            KeyringError::BadEncoding(vec![1, 2, 3]),
            KeyringError::BadDataFormat(
                vec![1, 2, 3],
                Box::new(std::io::Error::other("bad")) as keyring_core::error::PlatformError,
            ),
            KeyringError::BadStoreFormat("malformed".into()),
            KeyringError::Invalid("attr".into(), "reason".into()),
            KeyringError::Ambiguous(vec![]),
            KeyringError::NoDefaultStore,
            KeyringError::NotSupportedByStore("nope".into()),
            KeyringError::PlatformFailure(
                Box::new(std::io::Error::other("fail")) as keyring_core::error::PlatformError
            ),
        ] {
            assert_eq!(map_keyring_error(error), StoreError::Other);
        }
    }

    /// `PlatformError` is a `Box<dyn Error + Send + Sync>`; confirm the
    /// construction above matches the real type so this test does not rot.
    #[test]
    fn platform_error_is_constructible() {
        let error: KeyringError =
            KeyringError::PlatformFailure(Box::new(std::io::Error::other("x")));
        assert!(format!("{error}").contains("Platform failure"));
    }
}
