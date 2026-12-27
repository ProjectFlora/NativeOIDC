//! The C ABI of host-supplied state stores and stored sessions.

use std::{
    cell::Cell,
    ffi::{c_char, c_void, CStr, CString},
    ptr,
    sync::Arc,
};

use async_trait::async_trait;

use crate::{
    AuthError, AuthenticationStateStore, ReqwestTransport, StoreConformanceError, StoreError,
    StoredSessionError,
};

use super::abi::{
    blocking_runtime, copy_utf8_string, result, NativeOidcWindowsCancellationHandle,
    NativeOidcWindowsResult, STATUS_CANCELLED, STATUS_ERROR, STATUS_SUCCESS,
};
use super::session::{WindowsSession, WindowsSessionError, WindowsSessionRefreshRequest};

const STATUS_STORE_FAILED: i32 = 3;
const STATUS_REFRESHED_BUT_NOT_SAVED: i32 = 4;
const STATUS_INVALID_STORED_STATE: i32 = 5;
const STATUS_SIGNED_OUT: i32 = 6;

const STORE_SUCCESS: i32 = 0;
const STORE_UNAVAILABLE: i32 = 1;
const STORE_ACCESS_DENIED: i32 = 2;
const STORE_VALUE_TOO_LARGE: i32 = 3;
const STORE_OTHER: i32 = 4;

thread_local! {
    /// Set while this thread runs a store callback.
    static IN_STORE_CALLBACK: Cell<bool> = const { Cell::new(false) };
}

/// Returns whether the current thread runs a store callback. A blocking
/// function must not start then: the thread already runs an async runtime.
pub(super) fn in_store_callback() -> bool {
    IN_STORE_CALLBACK.get()
}

/// Runs a callback with [`in_store_callback`] set, and returns its status.
fn run_callback(callback: impl FnOnce() -> i32) -> Result<(), StoreError> {
    IN_STORE_CALLBACK.set(true);
    let status = callback();
    IN_STORE_CALLBACK.set(false);
    match status {
        STORE_SUCCESS => Ok(()),
        STORE_UNAVAILABLE => Err(StoreError::Unavailable),
        STORE_ACCESS_DENIED => Err(StoreError::AccessDenied),
        STORE_VALUE_TOO_LARGE => Err(StoreError::ValueTooLarge),
        _ => Err(StoreError::Other),
    }
}

fn store_status(error: StoreError) -> i32 {
    match error {
        StoreError::Unavailable => STORE_UNAVAILABLE,
        StoreError::AccessDenied => STORE_ACCESS_DENIED,
        StoreError::ValueTooLarge => STORE_VALUE_TOO_LARGE,
        StoreError::Other => STORE_OTHER,
    }
}

/// Receives the value that a load callback found.
///
/// See [`native_oidc_windows_loaded_value_set`].
#[derive(Default)]
pub struct NativeOidcWindowsLoadedValue {
    value: Option<String>,
    invalid: bool,
}

/// Loads the value saved for a key into the last argument, or leaves it unset
/// when there is no entry. Returns a store status.
pub type NativeOidcWindowsStoreLoad = unsafe extern "C" fn(
    context: *mut c_void,
    key_utf8: *const c_char,
    loaded: *mut NativeOidcWindowsLoadedValue,
) -> i32;

/// Saves the value for a key, replacing any entry. Returns a store status.
pub type NativeOidcWindowsStoreSave = unsafe extern "C" fn(
    context: *mut c_void,
    key_utf8: *const c_char,
    state_json_utf8: *const c_char,
) -> i32;

/// Deletes the entry for a key, if there is one. Returns a store status.
pub type NativeOidcWindowsStoreRemove =
    unsafe extern "C" fn(context: *mut c_void, key_utf8: *const c_char) -> i32;

/// The callbacks of a host-supplied state store.
///
/// The functions copy this structure, so it can be freed after the call.
/// `context` and the callbacks must stay valid until the session is freed.
///
/// The library calls a callback on the thread that called the session
/// function, before that function returns. The calls of one session never
/// overlap; sessions that share a `context` can call it at the same time. The
/// strings are valid only during the callback. A callback must not let an
/// exception escape, must not free the session, and must not call a blocking
/// function of this library, which returns an error in that case.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeOidcWindowsStateStore {
    /// Passed to every callback; may be null.
    pub context: *mut c_void,
    /// Loads an entry.
    pub load: Option<NativeOidcWindowsStoreLoad>,
    /// Saves an entry.
    pub save: Option<NativeOidcWindowsStoreSave>,
    /// Deletes an entry.
    pub remove: Option<NativeOidcWindowsStoreRemove>,
}

/// Lets the core call the callbacks of the host.
///
/// The callbacks are synchronous, so a call that has started always finishes
/// before the next one, as the store contract requires.
struct CallbackStore {
    context: *mut c_void,
    load: NativeOidcWindowsStoreLoad,
    save: NativeOidcWindowsStoreSave,
    remove: NativeOidcWindowsStoreRemove,
}

// SAFETY: the contract of `NativeOidcWindowsStateStore` lets the library call
// the callbacks with `context` on any thread that calls a session function.
unsafe impl Send for CallbackStore {}
// SAFETY: as above.
unsafe impl Sync for CallbackStore {}

impl CallbackStore {
    /// # Safety
    ///
    /// `store` must be null or point to a valid structure.
    unsafe fn copy_from(
        store: *const NativeOidcWindowsStateStore,
    ) -> Result<Arc<dyn AuthenticationStateStore>, &'static str> {
        let store = store.as_ref().ok_or("store must not be null")?;
        match (store.load, store.save, store.remove) {
            (Some(load), Some(save), Some(remove)) => Ok(Arc::new(Self {
                context: store.context,
                load,
                save,
                remove,
            })),
            _ => Err("store callbacks must not be null"),
        }
    }
}

fn c_string(value: &str) -> Result<CString, StoreError> {
    // Keys come from C strings and JSON escapes NUL, so this does not fail.
    CString::new(value).map_err(|_| StoreError::Other)
}

#[async_trait]
impl AuthenticationStateStore for CallbackStore {
    async fn load(&self, key: &str) -> Result<Option<String>, StoreError> {
        let key = c_string(key)?;
        let mut loaded = NativeOidcWindowsLoadedValue::default();
        // SAFETY: the host guarantees valid callbacks; the arguments live
        // until the callback returns.
        run_callback(|| unsafe { (self.load)(self.context, key.as_ptr(), &mut loaded) })?;
        if loaded.invalid {
            return Err(StoreError::Other);
        }
        Ok(loaded.value)
    }

    async fn save(&self, key: &str, serialized_state: &str) -> Result<(), StoreError> {
        let key = c_string(key)?;
        let state = c_string(serialized_state)?;
        // SAFETY: as in `load`.
        run_callback(|| unsafe { (self.save)(self.context, key.as_ptr(), state.as_ptr()) })
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        let key = c_string(key)?;
        // SAFETY: as in `load`.
        run_callback(|| unsafe { (self.remove)(self.context, key.as_ptr()) })
    }
}

/// Opaque handle of authentication state bound to an entry in a
/// host-supplied store.
///
/// The session decides when the store is called: a refresh saves the new
/// state after every success, and sign-out deletes it. The token requests and
/// the store calls run one at a time, so a refresh that finishes late cannot
/// write the state back after sign-out. The discovery of a refresh with
/// `issuer` comes before that and is not ordered between concurrent
/// refreshes. The functions may be called from several threads at once.
///
/// Use only one session for a key at a time. After a sign-out, create the
/// next session for the key only when the sign-out has succeeded.
pub struct NativeOidcWindowsStoredSession {
    session: WindowsSession,
}

fn session_error(error: &WindowsSessionError) -> *mut NativeOidcWindowsResult {
    let (status, store_error) = match error {
        WindowsSessionError::Session(error) => match error {
            StoredSessionError::Auth(AuthError::Cancelled) => (STATUS_CANCELLED, None),
            StoredSessionError::Auth(_) => (STATUS_ERROR, None),
            StoredSessionError::Store(error) => (STATUS_STORE_FAILED, Some(*error)),
            StoredSessionError::RefreshedButNotSaved(error) => {
                (STATUS_REFRESHED_BUT_NOT_SAVED, Some(*error))
            }
            StoredSessionError::InvalidStoredState => (STATUS_INVALID_STORED_STATE, None),
            StoredSessionError::SignedOut => (STATUS_SIGNED_OUT, None),
        },
        WindowsSessionError::Operation(_) => (STATUS_ERROR, None),
    };
    NativeOidcWindowsResult::with_store_status(
        status,
        error.to_string(),
        store_error.map_or(STORE_SUCCESS, store_status),
    )
}

fn session_result(outcome: Result<(), WindowsSessionError>) -> *mut NativeOidcWindowsResult {
    match outcome {
        Ok(()) => result(STATUS_SUCCESS, ""),
        Err(error) => session_error(&error),
    }
}

/// Runs a session operation on the calling thread.
fn block_on<T>(
    operation: impl std::future::Future<Output = Result<T, WindowsSessionError>>,
) -> Result<T, WindowsSessionError> {
    blocking_runtime()?.block_on(operation)
}

/// Sets the value that a load callback found, copying it.
///
/// Call this from the load callback, with its `loaded` argument, when there
/// is an entry. A value that is not valid UTF-8 makes the load fail. Null
/// arguments are ignored.
///
/// # Safety
///
/// `loaded` must be null or the argument of a load callback that has not
/// returned. `value_utf8` must be null or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn native_oidc_windows_loaded_value_set(
    loaded: *mut NativeOidcWindowsLoadedValue,
    value_utf8: *const c_char,
) {
    let Some(loaded) = loaded.as_mut() else {
        return;
    };
    if value_utf8.is_null() {
        return;
    }
    let value = CStr::from_ptr(value_utf8).to_str();
    loaded.invalid = value.is_err();
    loaded.value = value.ok().map(str::to_owned);
}

/// Binds new authentication state, for example the value of a successful
/// authorization result, to an entry in a store.
///
/// On success, sets `session` to a handle that must be freed with
/// [`native_oidc_windows_stored_session_free`], and the result value is empty.
/// Otherwise, sets it to null. This does not call the store: call
/// [`native_oidc_windows_stored_session_save`] next. If that fails, the
/// session still holds the tokens and the save can be retried.
///
/// # Safety
///
/// `store` must be null or point to a structure that follows the rules of
/// [`NativeOidcWindowsStateStore`]. The strings must be null or valid
/// NUL-terminated strings. `session` must be null or valid for a write.
#[no_mangle]
pub unsafe extern "C" fn native_oidc_windows_stored_session_create(
    store: *const NativeOidcWindowsStateStore,
    key_utf8: *const c_char,
    state_json_utf8: *const c_char,
    session: *mut *mut NativeOidcWindowsStoredSession,
) -> *mut NativeOidcWindowsResult {
    if session.is_null() {
        return result(STATUS_ERROR, "session output must not be null");
    }
    *session = ptr::null_mut();
    let store = match CallbackStore::copy_from(store) {
        Ok(store) => store,
        Err(error) => return result(STATUS_ERROR, error),
    };
    let key = match copy_utf8_string(key_utf8) {
        Ok(key) => key,
        Err(error) => return result(STATUS_ERROR, error),
    };
    let state_json = match copy_utf8_string(state_json_utf8) {
        Ok(state_json) => state_json,
        Err(error) => return result(STATUS_ERROR, error),
    };
    match WindowsSession::create(store, key, &state_json) {
        Ok(created) => {
            *session = Box::into_raw(Box::new(NativeOidcWindowsStoredSession {
                session: created,
            }));
            result(STATUS_SUCCESS, "")
        }
        Err(error) => session_error(&error),
    }
}

/// Loads the state saved for a key from a store.
///
/// On success, the result value is empty and `session` is set to a handle
/// that must be freed with [`native_oidc_windows_stored_session_free`], or to
/// null when there is no entry. On failure, `session` is set to null.
///
/// Accepts the state JSON that a host saved without a store. Blocks while the
/// load callback runs. This does not contact the provider.
///
/// # Safety
///
/// As [`native_oidc_windows_stored_session_create`].
#[no_mangle]
pub unsafe extern "C" fn native_oidc_windows_stored_session_restore(
    store: *const NativeOidcWindowsStateStore,
    key_utf8: *const c_char,
    session: *mut *mut NativeOidcWindowsStoredSession,
) -> *mut NativeOidcWindowsResult {
    if session.is_null() {
        return result(STATUS_ERROR, "session output must not be null");
    }
    *session = ptr::null_mut();
    let store = match CallbackStore::copy_from(store) {
        Ok(store) => store,
        Err(error) => return result(STATUS_ERROR, error),
    };
    let key = match copy_utf8_string(key_utf8) {
        Ok(key) => key,
        Err(error) => return result(STATUS_ERROR, error),
    };
    match block_on(WindowsSession::restore(store, key)) {
        Ok(restored) => {
            if let Some(restored) = restored {
                *session = Box::into_raw(Box::new(NativeOidcWindowsStoredSession {
                    session: restored,
                }));
            }
            result(STATUS_SUCCESS, "")
        }
        Err(error) => session_error(&error),
    }
}

/// Returns the current authentication state as JSON in the result value.
///
/// The value contains sensitive tokens. It is a snapshot that later
/// refreshes do not change. This does not call the store and does not wait
/// for a running operation.
///
/// # Safety
///
/// `session` must be null or a live session handle.
#[no_mangle]
pub unsafe extern "C" fn native_oidc_windows_stored_session_state(
    session: *const NativeOidcWindowsStoredSession,
) -> *mut NativeOidcWindowsResult {
    let Some(session) = session.as_ref() else {
        return result(STATUS_ERROR, "session must not be null");
    };
    match session.session.state_json() {
        Ok(state) => result(STATUS_SUCCESS, state),
        Err(error) => session_error(&error),
    }
}

/// Returns `1` when the session holds state that the store does not have, and
/// `0` otherwise, also for a null or signed-out session.
///
/// # Safety
///
/// `session` must be null or a live session handle.
#[no_mangle]
pub unsafe extern "C" fn native_oidc_windows_stored_session_has_unsaved_changes(
    session: *const NativeOidcWindowsStoredSession,
) -> i32 {
    session
        .as_ref()
        .map_or(0, |session| session.session.has_unsaved_changes().into())
}

/// Saves the current state to the store, without refreshing it.
///
/// Call this after [`native_oidc_windows_stored_session_create`], and to retry
/// after a refresh that was not saved. Blocks until the save has finished.
///
/// # Safety
///
/// `session` must be null or a live session handle.
#[no_mangle]
pub unsafe extern "C" fn native_oidc_windows_stored_session_save(
    session: *const NativeOidcWindowsStoredSession,
) -> *mut NativeOidcWindowsResult {
    let Some(session) = session.as_ref() else {
        return result(STATUS_ERROR, "session must not be null");
    };
    session_result(block_on(session.session.save()))
}

/// Refreshes the tokens and saves the new state to the store.
///
/// The UTF-8 JSON request is that of
/// [`native_oidc_windows_refresh`](super::native_oidc_windows_refresh)
/// without `state`. Blocks until the operation has finished. On success, the
/// result value is empty; read the tokens with
/// [`native_oidc_windows_stored_session_state`].
///
/// Cancellation applies until the token response is received. After that, the
/// new state is validated and saved even when the caller cancels, because the
/// provider may have invalidated the previous refresh token.
///
/// When the refresh fails, the state and the store are unchanged. When only
/// saving fails, the status is `4`: the session holds the new tokens, and
/// [`native_oidc_windows_stored_session_save`] retries without another
/// refresh.
///
/// # Safety
///
/// `session` must be null or a live session handle. `request_json_utf8` must
/// be null or a valid NUL-terminated string. `cancellation` must be null or a
/// live cancellation handle that remains alive until this function returns.
#[no_mangle]
pub unsafe extern "C" fn native_oidc_windows_stored_session_refresh(
    session: *const NativeOidcWindowsStoredSession,
    request_json_utf8: *const c_char,
    cancellation: *const NativeOidcWindowsCancellationHandle,
) -> *mut NativeOidcWindowsResult {
    let Some(session) = session.as_ref() else {
        return result(STATUS_ERROR, "session must not be null");
    };
    let Some(cancellation) = cancellation.as_ref() else {
        return result(STATUS_ERROR, "cancellation handle must not be null");
    };
    let request_json = match copy_utf8_string(request_json_utf8) {
        Ok(request_json) => request_json,
        Err(error) => return result(STATUS_ERROR, error),
    };
    let request = match serde_json::from_str::<WindowsSessionRefreshRequest>(&request_json) {
        Ok(request) => request,
        // The parser's message is dropped because it can quote the input.
        Err(error) => {
            return result(
                STATUS_ERROR,
                format!(
                    "invalid refresh request at line {} column {}",
                    error.line(),
                    error.column()
                ),
            )
        }
    };
    let cancellation = cancellation.signal();
    session_result(block_on(async {
        let transport = ReqwestTransport::new()?;
        session
            .session
            .refresh(request, &transport, cancellation)
            .await
    }))
}

/// Signs out locally: drops the tokens and deletes the store entry.
///
/// The session is signed out at once, and a running refresh is interrupted. A
/// save that has already started is waited for, so that the delete comes last.
/// When deleting fails, the session stays signed out and the entry may still
/// exist: call this again to retry. After a success, further calls do
/// nothing.
///
/// This does not contact the provider. To revoke the tokens or end the
/// provider session, read what those calls need from
/// [`native_oidc_windows_stored_session_state`] first.
///
/// # Safety
///
/// `session` must be null or a live session handle.
#[no_mangle]
pub unsafe extern "C" fn native_oidc_windows_stored_session_sign_out(
    session: *const NativeOidcWindowsStoredSession,
) -> *mut NativeOidcWindowsResult {
    let Some(session) = session.as_ref() else {
        return result(STATUS_ERROR, "session must not be null");
    };
    session_result(block_on(session.session.sign_out()))
}

/// Frees a session handle. This does not call the store: unsaved state is
/// lost, and a saved entry stays.
///
/// # Safety
///
/// `session` must be null or a live session handle that no other call is
/// using.
#[no_mangle]
pub unsafe extern "C" fn native_oidc_windows_stored_session_free(
    session: *mut NativeOidcWindowsStoredSession,
) {
    if !session.is_null() {
        drop(Box::from_raw(session));
    }
}

/// Returns the store status of a result.
///
/// The value is the error that the store reported when a session function
/// returned status `3` or `4`, or when a conformance check failed because of
/// it, and `0` for every other result.
///
/// # Safety
///
/// `result` must be null or a live result handle.
#[no_mangle]
pub unsafe extern "C" fn native_oidc_windows_result_store_status(
    result: *const NativeOidcWindowsResult,
) -> i32 {
    result
        .as_ref()
        .map_or(STORE_SUCCESS, NativeOidcWindowsResult::store_status)
}

/// Checks a store against the contract of [`AuthenticationStateStore`].
///
/// Intended for the tests of store authors. The checks write made-up values
/// to two keys that start with `key_prefix_utf8`, and delete both entries at
/// the end. Use a prefix that no real entry uses. On failure, the status is
/// `1` and the result value names the check that failed. See
/// [`check_state_store_conformance`](crate::check_state_store_conformance)
/// for what the checks cannot show.
///
/// # Safety
///
/// `store` must be null or point to a structure that follows the rules of
/// [`NativeOidcWindowsStateStore`], until this function returns.
/// `key_prefix_utf8` must be null or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn native_oidc_windows_check_state_store_conformance(
    store: *const NativeOidcWindowsStateStore,
    key_prefix_utf8: *const c_char,
) -> *mut NativeOidcWindowsResult {
    let store = match CallbackStore::copy_from(store) {
        Ok(store) => store,
        Err(error) => return result(STATUS_ERROR, error),
    };
    let key_prefix = match copy_utf8_string(key_prefix_utf8) {
        Ok(key_prefix) => key_prefix,
        Err(error) => return result(STATUS_ERROR, error),
    };
    let runtime = match blocking_runtime() {
        Ok(runtime) => runtime,
        Err(error) => return result(STATUS_ERROR, error.to_string()),
    };
    match runtime.block_on(crate::check_state_store_conformance(&*store, &key_prefix)) {
        Ok(()) => result(STATUS_SUCCESS, ""),
        Err(error) => {
            let status = match error {
                StoreConformanceError::StoreFailed { error, .. } => store_status(error),
                StoreConformanceError::UnexpectedResult { .. } => STORE_SUCCESS,
            };
            NativeOidcWindowsResult::with_store_status(STATUS_ERROR, error.to_string(), status)
        }
    }
}

#[cfg(test)]
mod tests;
