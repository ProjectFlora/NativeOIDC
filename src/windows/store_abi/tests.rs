use super::*;
use crate::windows::{
    native_oidc_windows_cancellation_cancel, native_oidc_windows_cancellation_free,
    native_oidc_windows_cancellation_new, native_oidc_windows_refresh,
    native_oidc_windows_result_free, native_oidc_windows_result_status,
    native_oidc_windows_result_value,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{ErrorKind, Read, Write},
    net::{TcpListener, TcpStream},
    sync::Mutex,
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// The context of the test callbacks.
#[derive(Default)]
struct HostStore {
    entries: Mutex<BTreeMap<String, String>>,
    /// Returned by the next callback instead of running it.
    next_status: Mutex<Option<i32>>,
    /// Makes the load callback return bytes that are not UTF-8.
    invalid_utf8: bool,
    /// Makes the save callback call a blocking function.
    nested: Mutex<Vec<(i32, String)>>,
    call_nested: bool,
}

impl HostStore {
    fn callbacks(&self) -> NativeOidcWindowsStateStore {
        NativeOidcWindowsStateStore {
            context: ptr::from_ref(self).cast_mut().cast(),
            load: Some(load),
            save: Some(save),
            remove: Some(remove),
        }
    }

    fn fail_next(&self, status: i32) {
        *self.next_status.lock().unwrap() = Some(status);
    }

    fn saved(&self) -> Option<Value> {
        let entries = self.entries.lock().unwrap();
        entries
            .get("account")
            .map(|state| serde_json::from_str(state).unwrap())
    }
}

unsafe fn host<'a>(context: *mut c_void) -> &'a HostStore {
    &*context.cast::<HostStore>()
}

unsafe fn text(value: *const c_char) -> String {
    CStr::from_ptr(value).to_str().unwrap().to_owned()
}

unsafe extern "C" fn load(
    context: *mut c_void,
    key: *const c_char,
    loaded: *mut NativeOidcWindowsLoadedValue,
) -> i32 {
    let host = host(context);
    if let Some(status) = host.next_status.lock().unwrap().take() {
        return status;
    }
    if host.invalid_utf8 {
        native_oidc_windows_loaded_value_set(loaded, c"\xff".as_ptr());
    } else if let Some(value) = host.entries.lock().unwrap().get(&text(key)) {
        let value = CString::new(value.as_str()).unwrap();
        native_oidc_windows_loaded_value_set(loaded, value.as_ptr());
    }
    STORE_SUCCESS
}

unsafe extern "C" fn save(context: *mut c_void, key: *const c_char, state: *const c_char) -> i32 {
    let host = host(context);
    if let Some(status) = host.next_status.lock().unwrap().take() {
        return status;
    }
    if host.call_nested {
        let cancellation = native_oidc_windows_cancellation_new();
        let request = refresh_request("http://127.0.0.1:9", Some(initial_state()));
        let refresh = native_oidc_windows_refresh(request.as_ptr(), cancellation);
        host.nested.lock().unwrap().push(take(refresh));
        native_oidc_windows_cancellation_free(cancellation);
        let conformance =
            native_oidc_windows_check_state_store_conformance(&host.callbacks(), c"test".as_ptr());
        host.nested.lock().unwrap().push(take(conformance));
    }
    host.entries.lock().unwrap().insert(text(key), text(state));
    STORE_SUCCESS
}

unsafe extern "C" fn remove(context: *mut c_void, key: *const c_char) -> i32 {
    let host = host(context);
    if let Some(status) = host.next_status.lock().unwrap().take() {
        return status;
    }
    host.entries.lock().unwrap().remove(&text(key));
    STORE_SUCCESS
}

fn initial_state() -> Value {
    json!({
        "token_response": {
            "access_token": "access-0",
            "token_type": "Bearer",
            "refresh_token": "refresh-0",
        },
        "expires_at": null,
    })
}

fn refresh_request(base_url: &str, state: Option<Value>) -> CString {
    let mut request = json!({
        "authorization_endpoint": format!("{base_url}/authorize"),
        "token_endpoint": format!("{base_url}/token"),
        "client_id": "windows-client",
    });
    if let Some(state) = state {
        request["state"] = state;
    }
    CString::new(request.to_string()).unwrap()
}

/// Reads and frees a result.
fn take(result: *mut NativeOidcWindowsResult) -> (i32, String) {
    let (status, value, _) = take_with_store_status(result);
    (status, value)
}

fn take_with_store_status(result: *mut NativeOidcWindowsResult) -> (i32, String, i32) {
    unsafe {
        let taken = (
            native_oidc_windows_result_status(result),
            text(native_oidc_windows_result_value(result)),
            native_oidc_windows_result_store_status(result),
        );
        native_oidc_windows_result_free(result);
        taken
    }
}

fn success() -> (i32, String) {
    (STATUS_SUCCESS, String::new())
}

/// Frees the session at the end of a test.
struct Session(*mut NativeOidcWindowsStoredSession);

impl Session {
    fn create(store: &HostStore) -> Self {
        let state = CString::new(initial_state().to_string()).unwrap();
        let mut session = ptr::null_mut();
        // The structure is copied, so a temporary is enough.
        let created = unsafe {
            native_oidc_windows_stored_session_create(
                &store.callbacks(),
                c"account".as_ptr(),
                state.as_ptr(),
                &mut session,
            )
        };
        assert_eq!(take(created), success());
        assert!(!session.is_null());
        Self(session)
    }

    fn state(&self) -> (i32, String) {
        take(unsafe { native_oidc_windows_stored_session_state(self.0) })
    }

    fn refresh_token(&self) -> String {
        let (status, state) = self.state();
        assert_eq!(status, STATUS_SUCCESS);
        let state: Value = serde_json::from_str(&state).unwrap();
        state["token_response"]["refresh_token"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn has_unsaved_changes(&self) -> i32 {
        unsafe { native_oidc_windows_stored_session_has_unsaved_changes(self.0) }
    }

    fn save(&self) -> (i32, String, i32) {
        take_with_store_status(unsafe { native_oidc_windows_stored_session_save(self.0) })
    }

    fn sign_out(&self) -> (i32, String, i32) {
        take_with_store_status(unsafe { native_oidc_windows_stored_session_sign_out(self.0) })
    }

    fn refresh(&self, request: &CString) -> (i32, String, i32) {
        unsafe {
            let cancellation = native_oidc_windows_cancellation_new();
            let refreshed =
                native_oidc_windows_stored_session_refresh(self.0, request.as_ptr(), cancellation);
            native_oidc_windows_cancellation_free(cancellation);
            take_with_store_status(refreshed)
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { native_oidc_windows_stored_session_free(self.0) };
    }
}

fn restore(store: &HostStore) -> ((i32, String, i32), Option<Session>) {
    let mut session = ptr::null_mut();
    let restored = unsafe {
        native_oidc_windows_stored_session_restore(
            &store.callbacks(),
            c"account".as_ptr(),
            &mut session,
        )
    };
    (
        take_with_store_status(restored),
        (!session.is_null()).then_some(Session(session)),
    )
}

/// Bounds the waits of the test server, so that a missing or incomplete
/// request fails the test instead of hanging it.
const SERVER_TIMEOUT: Duration = Duration::from_secs(30);

fn accept(listener: &TcpListener) -> TcpStream {
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + SERVER_TIMEOUT;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(SERVER_TIMEOUT)).unwrap();
                return stream;
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                assert!(Instant::now() < deadline, "no request arrived");
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("accept failed: {error}"),
        }
    }
}

/// Answers one token request with rotated tokens. Check the refresh result
/// before joining the thread: when no request was sent, the result says why.
fn serve_refresh() -> (String, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let served = std::thread::spawn(move || {
        let mut stream = accept(&listener);
        let mut request = Vec::new();
        let mut buffer = [0; 4096];
        while !String::from_utf8_lossy(&request).contains("refresh_token=") {
            let read = stream.read(&mut buffer).unwrap();
            assert_ne!(read, 0, "the connection closed before the request body");
            request.extend_from_slice(&buffer[..read]);
        }
        let body =
            r#"{"access_token":"access-1","token_type":"Bearer","refresh_token":"refresh-1"}"#;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        String::from_utf8(request).unwrap()
    });
    (base_url, served)
}

#[test]
fn session_saves_restores_refreshes_and_signs_out() {
    let store = HostStore::default();
    assert_eq!(restore(&store).0, (STATUS_SUCCESS, String::new(), 0));
    assert!(restore(&store).1.is_none());

    let session = Session::create(&store);
    assert_eq!(session.has_unsaved_changes(), 1);
    assert!(store.saved().is_none());
    assert_eq!(session.save(), (STATUS_SUCCESS, String::new(), 0));
    assert_eq!(session.has_unsaved_changes(), 0);
    drop(session);

    let session = restore(&store).1.unwrap();
    assert_eq!(session.refresh_token(), "refresh-0");
    let (base_url, served) = serve_refresh();
    let refreshed = session.refresh(&refresh_request(&base_url, None));
    assert_eq!(refreshed, (STATUS_SUCCESS, String::new(), 0));
    assert!(served.join().unwrap().contains("refresh_token=refresh-0"));
    assert_eq!(session.refresh_token(), "refresh-1");
    assert_eq!(
        store.saved().unwrap()["token_response"]["refresh_token"],
        "refresh-1"
    );

    assert_eq!(session.sign_out(), (STATUS_SUCCESS, String::new(), 0));
    assert!(store.saved().is_none());
    assert_eq!(session.state().0, STATUS_SIGNED_OUT);
    assert_eq!(session.save().0, STATUS_SIGNED_OUT);
    assert_eq!(
        session
            .refresh(&refresh_request("http://127.0.0.1:9", None))
            .0,
        STATUS_SIGNED_OUT
    );
    assert_eq!(session.has_unsaved_changes(), 0);
}

#[test]
fn a_save_failure_after_a_refresh_can_be_retried() {
    let store = HostStore::default();
    let session = Session::create(&store);
    assert_eq!(session.save().0, STATUS_SUCCESS);

    store.fail_next(STORE_ACCESS_DENIED);
    let (base_url, served) = serve_refresh();
    let refreshed = session.refresh(&refresh_request(&base_url, None));
    assert_eq!(
        refreshed,
        (
            STATUS_REFRESHED_BUT_NOT_SAVED,
            "tokens were refreshed but not saved: access to the store was denied".to_owned(),
            STORE_ACCESS_DENIED
        )
    );
    served.join().unwrap();
    assert_eq!(session.refresh_token(), "refresh-1");
    assert_eq!(session.has_unsaved_changes(), 1);
    assert_eq!(
        store.saved().unwrap()["token_response"]["refresh_token"],
        "refresh-0"
    );

    assert_eq!(session.save().0, STATUS_SUCCESS);
    assert_eq!(
        store.saved().unwrap()["token_response"]["refresh_token"],
        "refresh-1"
    );
}

#[test]
fn store_errors_keep_their_status() {
    let store = HostStore::default();
    let session = Session::create(&store);
    for (returned, reported) in [
        (STORE_UNAVAILABLE, STORE_UNAVAILABLE),
        (STORE_ACCESS_DENIED, STORE_ACCESS_DENIED),
        (STORE_VALUE_TOO_LARGE, STORE_VALUE_TOO_LARGE),
        (STORE_OTHER, STORE_OTHER),
        (-1, STORE_OTHER),
        (99, STORE_OTHER),
    ] {
        store.fail_next(returned);
        let (status, _, store_status) = session.save();
        assert_eq!((status, store_status), (STATUS_STORE_FAILED, reported));

        store.fail_next(returned);
        let ((status, _, store_status), restored) = restore(&store);
        assert_eq!((status, store_status), (STATUS_STORE_FAILED, reported));
        assert!(restored.is_none());
    }

    assert_eq!(session.save().0, STATUS_SUCCESS);
    store.fail_next(STORE_UNAVAILABLE);
    let (status, _, store_status) = session.sign_out();
    assert_eq!(
        (status, store_status),
        (STATUS_STORE_FAILED, STORE_UNAVAILABLE)
    );
    assert_eq!(session.state().0, STATUS_SIGNED_OUT);
    assert!(store.saved().is_some());
    assert_eq!(session.sign_out().0, STATUS_SUCCESS);
    assert!(store.saved().is_none());
}

#[test]
fn unusable_stored_values_are_reported_and_kept() {
    let store = HostStore::default();
    store
        .entries
        .lock()
        .unwrap()
        .insert("account".to_owned(), "secret-token".to_owned());
    let (restored, session) = restore(&store);
    assert_eq!(
        restored,
        (
            STATUS_INVALID_STORED_STATE,
            "the stored authentication state is invalid".to_owned(),
            0
        )
    );
    assert!(session.is_none());
    assert_eq!(store.entries.lock().unwrap().len(), 1);

    let store = HostStore {
        invalid_utf8: true,
        ..HostStore::default()
    };
    let ((status, _, store_status), session) = restore(&store);
    assert_eq!((status, store_status), (STATUS_STORE_FAILED, STORE_OTHER));
    assert!(session.is_none());
}

#[test]
fn a_blocking_call_in_a_callback_fails_without_a_panic() {
    let store = HostStore {
        call_nested: true,
        ..HostStore::default()
    };
    let session = Session::create(&store);
    assert_eq!(session.save().0, STATUS_SUCCESS);
    let expected = (
        STATUS_ERROR,
        "a store callback must not call a blocking function".to_owned(),
    );
    assert_eq!(*store.nested.lock().unwrap(), [expected.clone(), expected]);
    // The mark is removed when the callback returns.
    assert_eq!(session.sign_out().0, STATUS_SUCCESS);
}

#[test]
fn a_cancelled_refresh_keeps_the_state() {
    let store = HostStore::default();
    let session = Session::create(&store);
    let request = refresh_request("http://127.0.0.1:9", None);
    let refreshed = unsafe {
        let cancellation = native_oidc_windows_cancellation_new();
        native_oidc_windows_cancellation_cancel(cancellation);
        let refreshed =
            native_oidc_windows_stored_session_refresh(session.0, request.as_ptr(), cancellation);
        native_oidc_windows_cancellation_free(cancellation);
        take(refreshed)
    };
    assert_eq!(refreshed.0, STATUS_CANCELLED);
    assert_eq!(session.refresh_token(), "refresh-0");
}

#[test]
fn conformance_checks_report_the_store() {
    let check = |store: &HostStore| {
        take_with_store_status(unsafe {
            native_oidc_windows_check_state_store_conformance(&store.callbacks(), c"test".as_ptr())
        })
    };
    let store = HostStore::default();
    assert_eq!(check(&store), (STATUS_SUCCESS, String::new(), 0));
    assert!(store.entries.lock().unwrap().is_empty());

    store.fail_next(STORE_UNAVAILABLE);
    let (status, message, store_status) = check(&store);
    assert_eq!((status, store_status), (STATUS_ERROR, STORE_UNAVAILABLE));
    assert!(message.contains("deleting a missing entry succeeds"));
}

#[test]
fn invalid_arguments_return_an_error() {
    let store = HostStore::default();
    let callbacks = store.callbacks();
    let incomplete = NativeOidcWindowsStateStore {
        remove: None,
        ..callbacks
    };
    let state = CString::new(initial_state().to_string()).unwrap();
    let key = c"account".as_ptr();
    let null = ptr::null();
    unsafe {
        // Overwritten with null, so that a host never frees garbage.
        let mut session = ptr::dangling_mut();
        for (store, key, state, message) in [
            (ptr::null(), key, state.as_ptr(), "store must not be null"),
            (
                ptr::from_ref(&incomplete),
                key,
                state.as_ptr(),
                "store callbacks must not be null",
            ),
            (
                &callbacks,
                null,
                state.as_ptr(),
                "input string must not be null",
            ),
            (&callbacks, key, null, "input string must not be null"),
            (
                &callbacks,
                c"".as_ptr(),
                state.as_ptr(),
                "invalid input: store key must not be empty",
            ),
            (
                &callbacks,
                key,
                c"secret-token".as_ptr(),
                "invalid input: state must be serialized authentication state",
            ),
        ] {
            let created =
                native_oidc_windows_stored_session_create(store, key, state, &mut session);
            assert_eq!(take(created), (STATUS_ERROR, message.to_owned()));
            assert!(session.is_null());
        }
        for result in [
            native_oidc_windows_stored_session_create(
                &callbacks,
                key,
                state.as_ptr(),
                ptr::null_mut(),
            ),
            native_oidc_windows_stored_session_restore(&callbacks, key, ptr::null_mut()),
            native_oidc_windows_stored_session_restore(ptr::null(), key, &mut session),
            native_oidc_windows_stored_session_restore(&callbacks, null, &mut session),
            native_oidc_windows_stored_session_state(ptr::null()),
            native_oidc_windows_stored_session_save(ptr::null()),
            native_oidc_windows_stored_session_sign_out(ptr::null()),
            native_oidc_windows_stored_session_refresh(ptr::null(), null, ptr::null()),
            native_oidc_windows_check_state_store_conformance(ptr::null(), key),
            native_oidc_windows_check_state_store_conformance(&callbacks, null),
        ] {
            assert_eq!(take(result).0, STATUS_ERROR);
        }
        assert_eq!(
            native_oidc_windows_stored_session_has_unsaved_changes(ptr::null()),
            0
        );
        assert_eq!(native_oidc_windows_result_store_status(ptr::null()), 0);
        native_oidc_windows_stored_session_free(ptr::null_mut());
        native_oidc_windows_loaded_value_set(ptr::null_mut(), key);
        let mut loaded = NativeOidcWindowsLoadedValue::default();
        native_oidc_windows_loaded_value_set(&mut loaded, null);
        assert!(loaded.value.is_none() && !loaded.invalid);

        let session = Session::create(&store);
        let cancellation = native_oidc_windows_cancellation_new();
        for (request, cancellation) in [
            (c"{}".as_ptr(), ptr::null()),
            (null, cancellation.cast_const()),
            (c"not json".as_ptr(), cancellation.cast_const()),
        ] {
            let refreshed =
                native_oidc_windows_stored_session_refresh(session.0, request, cancellation);
            assert_eq!(take(refreshed).0, STATUS_ERROR);
        }
        // The parser would quote the text that has the wrong type.
        let refreshed = native_oidc_windows_stored_session_refresh(
            session.0,
            c"{\"client_id\":\"c\",\"additional_parameters\":\"secret-token\"}".as_ptr(),
            cancellation,
        );
        let (status, message) = take(refreshed);
        assert_eq!(status, STATUS_ERROR);
        assert!(
            message.starts_with("invalid refresh request at line 1 column "),
            "{message}"
        );
        native_oidc_windows_cancellation_free(cancellation);
    }
}
