//! Windows desktop C ABI for authorization, token refresh, end-session, and
//! token revocation through the external browser and loopback redirects.
//!
//! The module is split by layer: `data` holds the request, response, and
//! error types shared by the operations; `loopback` implements the loopback
//! callback listener; `ops` runs the blocking operations; `session` runs the
//! operations of a session with a host-supplied store; and `abi` and
//! `store_abi` expose the Windows C ABI.
#[cfg(windows)]
mod abi;
mod data;
mod loopback;
mod ops;
mod session;
#[cfg(windows)]
mod store_abi;

#[cfg(windows)]
pub use abi::{
    native_oidc_windows_authorize, native_oidc_windows_cancellation_cancel,
    native_oidc_windows_cancellation_free, native_oidc_windows_cancellation_new,
    native_oidc_windows_end_session, native_oidc_windows_id_token_claims,
    native_oidc_windows_refresh, native_oidc_windows_result_free,
    native_oidc_windows_result_status, native_oidc_windows_result_value,
    native_oidc_windows_revoke, NativeOidcWindowsCancellationHandle,
    NativeOidcWindowsEndSessionResult, NativeOidcWindowsIdTokenClaimsResult,
    NativeOidcWindowsRefreshResult, NativeOidcWindowsResult, NativeOidcWindowsRevocationResult,
};

#[cfg(windows)]
pub use store_abi::{
    native_oidc_windows_check_state_store_conformance, native_oidc_windows_loaded_value_set,
    native_oidc_windows_result_store_status, native_oidc_windows_stored_session_create,
    native_oidc_windows_stored_session_free,
    native_oidc_windows_stored_session_has_unsaved_changes,
    native_oidc_windows_stored_session_refresh, native_oidc_windows_stored_session_restore,
    native_oidc_windows_stored_session_save, native_oidc_windows_stored_session_sign_out,
    native_oidc_windows_stored_session_state, NativeOidcWindowsLoadedValue,
    NativeOidcWindowsStateStore, NativeOidcWindowsStoreLoad, NativeOidcWindowsStoreRemove,
    NativeOidcWindowsStoreSave, NativeOidcWindowsStoredSession,
};

// The v0.9.0 names of the result accessors. Kept exported so
// binaries built against the v0.9.0 header keep loading; v1.0.0 keeps them
// available and defers their removal; see the deprecated declarations in
// `abi`.
#[cfg(windows)]
#[allow(deprecated)]
pub use abi::{
    native_oidc_windows_authorization_result_free, native_oidc_windows_authorization_result_status,
    native_oidc_windows_authorization_result_value,
};
