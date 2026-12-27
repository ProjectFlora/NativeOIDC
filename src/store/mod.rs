//! The optional storage contract for authentication state, and the session
//! that decides when a store is called.

mod conformance;
mod memory;
mod session;

use async_trait::async_trait;

pub use conformance::{check_state_store_conformance, StoreConformanceError};
pub use memory::InMemoryStateStore;
pub(crate) use session::printable_error_code;
pub use session::{StoredSession, StoredSessionError};

/// Storage for serialized authentication state, supplied by the host.
///
/// The library ships no persistent implementation. The host chooses the
/// store and remains responsible for its security: the value contains tokens,
/// so an implementation must use protected storage, and must never log a
/// value or fall back to unprotected storage silently.
///
/// `key` is an opaque string chosen by the host. `serialized_state` is the
/// JSON form of [`AuthenticationState`](crate::AuthenticationState); a store
/// must return it unchanged and must not interpret it.
///
/// For one key, calls must take effect in the order they start, even when the
/// caller abandons a call by dropping its future. Otherwise, a save that was
/// abandoned could write the state back after a later delete.
///
/// [`check_state_store_conformance`] checks an implementation against this
/// contract.
#[async_trait]
pub trait AuthenticationStateStore: Send + Sync {
    /// Returns the value saved for `key`, or `None` when there is no entry.
    ///
    /// A missing entry is a normal result, not an error.
    async fn load(&self, key: &str) -> std::result::Result<Option<String>, StoreError>;

    /// Saves the value for `key`, replacing any existing entry.
    ///
    /// When this fails, the existing entry must stay unchanged.
    async fn save(&self, key: &str, serialized_state: &str) -> std::result::Result<(), StoreError>;

    /// Deletes the entry for `key`. Succeeds when there is no entry.
    async fn delete(&self, key: &str) -> std::result::Result<(), StoreError>;
}

/// Errors reported by an [`AuthenticationStateStore`].
///
/// The variants carry no message, so that a store cannot pass a stored value
/// into an error text or a log. A store that needs more detail for
/// diagnostics must record it on its own, without the value.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    /// The storage cannot be used now, for example because the device is
    /// locked. A later attempt may succeed.
    #[error("the store is unavailable")]
    Unavailable,
    /// The storage refused access, for example because of missing permission.
    #[error("access to the store was denied")]
    AccessDenied,
    /// The value exceeds the size that the storage accepts.
    #[error("the value is too large for the store")]
    ValueTooLarge,
    /// Any other failure.
    #[error("the store operation failed")]
    Other,
}
