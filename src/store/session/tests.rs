use std::{
    collections::VecDeque,
    future::{poll_fn, Future},
    task::Poll,
    time::{SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use http::{HeaderMap, Method, StatusCode};
use serde_json::{json, Value};
use tokio::sync::{Notify, Semaphore};
use url::{form_urlencoded, Url};

use super::*;
use crate::{
    id_token::tests::{jwks, TestKey},
    HttpRequest, HttpResponse, InMemoryStateStore, TokenResponse,
};

const KEY: &str = "secret-store-key";

/// An in-memory store with scripted failures and an optional gate that holds
/// a save after it has reached the store.
struct ScriptedStore {
    inner: InMemoryStateStore,
    save_errors: Mutex<VecDeque<StoreError>>,
    delete_errors: Mutex<VecDeque<StoreError>>,
    calls: Mutex<Vec<&'static str>>,
    save_started: Notify,
    save_permits: Semaphore,
}

impl ScriptedStore {
    fn new() -> Arc<Self> {
        Self::with_permits(Semaphore::MAX_PERMITS)
    }

    fn with_permits(permits: usize) -> Arc<Self> {
        Arc::new(Self {
            inner: InMemoryStateStore::new(),
            save_errors: Mutex::new(VecDeque::new()),
            delete_errors: Mutex::new(VecDeque::new()),
            calls: Mutex::new(Vec::new()),
            save_started: Notify::new(),
            save_permits: Semaphore::new(permits),
        })
    }

    fn fail_next_save(&self, error: StoreError) {
        self.save_errors.lock().unwrap().push_back(error);
    }

    fn fail_next_delete(&self, error: StoreError) {
        self.delete_errors.lock().unwrap().push_back(error);
    }

    fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().unwrap().clone()
    }

    async fn saved(&self) -> Option<Value> {
        let saved = self.inner.load(KEY).await.unwrap()?;
        Some(serde_json::from_str(&saved).unwrap())
    }

    async fn saved_refresh_token(&self) -> Option<String> {
        let saved = self.saved().await?;
        Some(
            saved["token_response"]["refresh_token"]
                .as_str()
                .unwrap()
                .to_owned(),
        )
    }
}

#[async_trait]
impl AuthenticationStateStore for ScriptedStore {
    async fn load(&self, key: &str) -> Result<Option<String>, StoreError> {
        self.calls.lock().unwrap().push("load");
        self.inner.load(key).await
    }

    async fn save(&self, key: &str, serialized_state: &str) -> Result<(), StoreError> {
        self.calls.lock().unwrap().push("save");
        self.save_started.notify_one();
        self.save_permits.acquire().await.unwrap().forget();
        let error = self.save_errors.lock().unwrap().pop_front();
        match error {
            Some(error) => Err(error),
            None => self.inner.save(key, serialized_state).await,
        }
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        self.calls.lock().unwrap().push("delete");
        let error = self.delete_errors.lock().unwrap().pop_front();
        match error {
            Some(error) => Err(error),
            None => self.inner.delete(key).await,
        }
    }
}

/// A provider that rotates the refresh token on each request and accepts
/// each refresh token once. Requests of the gated method wait for a permit.
struct RotatingProvider {
    valid_refresh_token: Mutex<String>,
    rotations: Mutex<u32>,
    /// Requests that reached the transport, including held ones.
    arrivals: Mutex<u32>,
    id_token: Option<(String, Value)>,
    /// How many of the next JWKS requests fail.
    jwks_failures: Mutex<u32>,
    gated: Option<Method>,
    started: Notify,
    permits: Semaphore,
}

impl RotatingProvider {
    fn new() -> Self {
        Self {
            valid_refresh_token: Mutex::new("refresh-0".to_owned()),
            rotations: Mutex::new(0),
            arrivals: Mutex::new(0),
            id_token: None,
            jwks_failures: Mutex::new(0),
            gated: None,
            started: Notify::new(),
            permits: Semaphore::new(0),
        }
    }

    fn gated(method: Method) -> Self {
        Self {
            gated: Some(method),
            ..Self::new()
        }
    }

    /// Returns an ID Token with every refresh.
    fn with_id_token(key: &TestKey) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let id_token = key.sign(json!({
            "iss": "https://issuer.example/",
            "sub": "user-123",
            "aud": "native-client",
            "exp": now + 300,
            "iat": now,
        }));
        Self {
            id_token: Some((id_token, jwks(&[key]))),
            ..Self::new()
        }
    }

    /// Returns an ID Token with every refresh, and holds the JWKS request.
    fn with_gated_jwks(key: &TestKey) -> Self {
        Self {
            gated: Some(Method::GET),
            ..Self::with_id_token(key)
        }
    }

    /// State that holds this provider's ID Token, so that a refresh loads the
    /// JWKS before the token request.
    fn state_with_id_token(&self) -> AuthenticationState {
        let mut response = initial_state().token_response().clone();
        response.id_token = self.id_token.as_ref().map(|(id_token, _)| id_token.clone());
        AuthenticationState::new(response).unwrap()
    }

    fn requests(&self) -> u32 {
        *self.rotations.lock().unwrap()
    }
}

fn response(status: StatusCode, body: &Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: HeaderMap::new(),
        body: serde_json::to_vec(body).unwrap(),
    }
}

#[async_trait]
impl HttpTransport for RotatingProvider {
    async fn execute(
        &self,
        request: HttpRequest,
        _cancellation: CancellationHandle,
    ) -> crate::Result<HttpResponse> {
        *self.arrivals.lock().unwrap() += 1;
        // Ignores cancellation: the core must drop an interrupted request.
        if self.gated.as_ref() == Some(&request.method) {
            self.started.notify_one();
            self.permits.acquire().await.unwrap().forget();
        }
        if request.method == Method::GET {
            let mut failures = self.jwks_failures.lock().unwrap();
            if *failures > 0 {
                *failures -= 1;
                return Err(AuthError::Transport);
            }
            let (_, keys) = self.id_token.as_ref().unwrap();
            return Ok(response(StatusCode::OK, keys));
        }
        let sent = form_urlencoded::parse(&request.body)
            .find(|(name, _)| name == "refresh_token")
            .unwrap()
            .1
            .into_owned();
        let mut valid = self.valid_refresh_token.lock().unwrap();
        if sent != *valid {
            return Ok(response(
                StatusCode::BAD_REQUEST,
                &json!({"error": "invalid_grant"}),
            ));
        }
        let mut rotations = self.rotations.lock().unwrap();
        *rotations += 1;
        *valid = format!("refresh-{rotations}");
        let mut body = json!({
            "access_token": format!("access-{rotations}"),
            "token_type": "Bearer",
            "refresh_token": valid.as_str(),
        });
        if let Some((id_token, _)) = &self.id_token {
            body["id_token"] = json!(id_token);
        }
        Ok(response(StatusCode::OK, &body))
    }
}

fn initial_state() -> AuthenticationState {
    AuthenticationState::new(TokenResponse {
        access_token: "access-0".to_owned(),
        token_type: "Bearer".to_owned(),
        expires_in: None,
        refresh_token: Some("refresh-0".to_owned()),
        scope: None,
        id_token: None,
        additional_parameters: BTreeMap::new(),
    })
    .unwrap()
}

async fn saved_session(store: &Arc<ScriptedStore>) -> StoredSession {
    saved_session_with(store, initial_state()).await
}

async fn saved_session_with(
    store: &Arc<ScriptedStore>,
    state: AuthenticationState,
) -> StoredSession {
    store
        .inner
        .save(KEY, &serde_json::to_string(&state).unwrap())
        .await
        .unwrap();
    let session = StoredSession::create(store.clone(), KEY, state).unwrap();
    session.lock_state().unsaved = false;
    session
}

async fn refresh(
    session: &StoredSession,
    provider: &dyn HttpTransport,
    cancellation: CancellationHandle,
) -> Result<(), StoredSessionError> {
    let configuration = ServiceConfiguration::new(
        Url::parse("https://issuer.example/authorize").unwrap(),
        Url::parse("https://issuer.example/token").unwrap(),
    )
    .unwrap()
    .with_id_token_validation(
        Url::parse("https://issuer.example/").unwrap(),
        Url::parse("https://issuer.example/keys").unwrap(),
    )
    .unwrap();
    session
        .refresh(
            &configuration,
            "native-client",
            &BTreeMap::new(),
            provider,
            cancellation,
        )
        .await
}

fn access_token(session: &StoredSession) -> String {
    session
        .state()
        .unwrap()
        .token_response()
        .access_token
        .clone()
}

/// Polls once and returns whether the future is still pending.
async fn is_pending<F: Future + Unpin>(future: &mut F) -> bool {
    poll_fn(|context| Poll::Ready(std::pin::Pin::new(&mut *future).poll(context).is_pending()))
        .await
}

#[tokio::test]
async fn new_state_is_saved_only_on_request_and_can_be_restored() {
    let store = ScriptedStore::new();
    let session = StoredSession::create(store.clone(), KEY, initial_state()).unwrap();
    assert!(session.has_unsaved_changes());
    assert!(store.calls().is_empty());

    store.fail_next_save(StoreError::AccessDenied);
    assert!(matches!(
        session.save().await,
        Err(StoredSessionError::Store(StoreError::AccessDenied))
    ));
    assert!(session.has_unsaved_changes());
    assert_eq!(access_token(&session), "access-0");

    session.save().await.unwrap();
    assert!(!session.has_unsaved_changes());

    let restored = StoredSession::restore(store, KEY).await.unwrap().unwrap();
    assert!(!restored.has_unsaved_changes());
    assert_eq!(access_token(&restored), "access-0");
}

#[tokio::test]
async fn a_missing_entry_restores_as_none() {
    let store = ScriptedStore::new();
    assert!(StoredSession::restore(store.clone(), KEY)
        .await
        .unwrap()
        .is_none());
    assert_eq!(store.calls(), ["load"]);
}

#[tokio::test]
async fn invalid_stored_data_is_reported_without_its_content_and_kept() {
    for invalid in [
        "",
        "secret-value",
        "{}",
        r#"{"token_response":{"access_token":"secret-value"}}"#,
        r#"{"token_response":"secret-value"}"#,
    ] {
        let store = ScriptedStore::new();
        store.inner.save(KEY, invalid).await.unwrap();
        let error = StoredSession::restore(store.clone(), KEY)
            .await
            .unwrap_err();
        assert!(matches!(error, StoredSessionError::InvalidStoredState));
        assert!(!format!("{error:?} {error}").contains("secret"));
        assert_eq!(
            store.inner.load(KEY).await.unwrap().as_deref(),
            Some(invalid)
        );
    }
}

#[tokio::test]
async fn state_json_saved_by_a_host_is_restored_without_migration() {
    // The form that v1.1.0 writes with an ID Token, and the older form
    // without the nonce and the claims.
    let current = json!({
        "token_response": {
            "access_token": "access-0",
            "token_type": "Bearer",
            "expires_in": 3600,
            "refresh_token": "refresh-0",
            "scope": "openid",
            "id_token": "header.payload.signature",
            "additional_parameters": {"tenant": "example"},
        },
        "expires_at": 1_800_000_000_u64,
        "oidc_nonce": "nonce",
        "id_token_claims": {
            "iss": "https://issuer.example/",
            "sub": "user-123",
            "aud": ["native-client"],
            "exp": 1_800_000_000_u64,
            "iat": 1_799_996_400_u64,
        },
    });
    let older = json!({
        "token_response": {
            "access_token": "access-0",
            "token_type": "Bearer",
            "refresh_token": "refresh-0",
        },
    });
    let store = ScriptedStore::new();
    for saved in [&current, &older] {
        store.inner.save(KEY, &saved.to_string()).await.unwrap();
        let session = StoredSession::restore(store.clone(), KEY)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(access_token(&session), "access-0");
        if saved == &current {
            assert_eq!(
                session
                    .state()
                    .unwrap()
                    .id_token_claims()
                    .unwrap()
                    .sub
                    .as_str(),
                "user-123"
            );
            session.save().await.unwrap();
            assert_eq!(store.saved().await.unwrap(), current);
        }
    }
}

#[tokio::test]
async fn an_empty_key_is_rejected_without_calling_the_store() {
    let store = ScriptedStore::new();
    assert!(matches!(
        StoredSession::create(store.clone(), "", initial_state()),
        Err(StoredSessionError::Auth(AuthError::InvalidInput(_)))
    ));
    assert!(matches!(
        StoredSession::restore(store.clone(), "").await,
        Err(StoredSessionError::Auth(AuthError::InvalidInput(_)))
    ));
    assert!(store.calls().is_empty());
}

#[tokio::test]
async fn refresh_saves_the_rotated_token() {
    let store = ScriptedStore::new();
    let session = saved_session(&store).await;
    let before = session.state().unwrap();
    let provider = RotatingProvider::new();

    refresh(&session, &provider, CancellationHandle::new())
        .await
        .unwrap();
    assert_eq!(access_token(&session), "access-1");
    assert!(!session.has_unsaved_changes());
    assert_eq!(
        store.saved_refresh_token().await.as_deref(),
        Some("refresh-1")
    );
    // A snapshot taken before does not change.
    assert_eq!(before.token_response().access_token, "access-0");
}

#[tokio::test]
async fn a_failed_refresh_changes_neither_the_state_nor_the_store() {
    let store = ScriptedStore::new();
    let session = saved_session(&store).await;
    let provider = RotatingProvider::new();
    *provider.valid_refresh_token.lock().unwrap() = "another".to_owned();

    assert!(matches!(
        refresh(&session, &provider, CancellationHandle::new()).await,
        Err(StoredSessionError::Auth(AuthError::AuthorizationServer { code, .. }))
            if code == "invalid_grant"
    ));
    assert_eq!(access_token(&session), "access-0");
    assert!(!session.has_unsaved_changes());
    assert!(store.calls().is_empty());
}

#[tokio::test]
async fn a_jwks_failure_before_the_token_request_does_not_consume_the_refresh_token() {
    let store = ScriptedStore::new();
    let provider = RotatingProvider::with_id_token(&TestKey::rs256());
    let session = saved_session_with(&store, provider.state_with_id_token()).await;
    *provider.jwks_failures.lock().unwrap() = 1;

    assert!(matches!(
        refresh(&session, &provider, CancellationHandle::new()).await,
        Err(StoredSessionError::Auth(AuthError::Transport))
    ));
    assert_eq!(provider.requests(), 0);
    assert_eq!(access_token(&session), "access-0");
    assert!(!session.has_unsaved_changes());
    assert!(store.calls().is_empty());

    refresh(&session, &provider, CancellationHandle::new())
        .await
        .unwrap();
    assert_eq!(
        store.saved_refresh_token().await.as_deref(),
        Some("refresh-1")
    );
}

#[tokio::test]
async fn a_jwks_failure_after_the_rotation_changes_neither_the_state_nor_the_store() {
    // Without an ID Token in the state, the JWKS is requested only after the
    // token response. This is the documented case that loses the new tokens.
    let store = ScriptedStore::new();
    let session = saved_session(&store).await;
    let provider = RotatingProvider::with_id_token(&TestKey::rs256());
    *provider.jwks_failures.lock().unwrap() = 1;

    assert!(matches!(
        refresh(&session, &provider, CancellationHandle::new()).await,
        Err(StoredSessionError::Auth(AuthError::Transport))
    ));
    assert_eq!(provider.requests(), 1);
    assert_eq!(access_token(&session), "access-0");
    assert!(!session.has_unsaved_changes());
    assert!(store.calls().is_empty());
}

#[tokio::test]
async fn cancelling_while_the_jwks_is_loaded_first_sends_no_token_request() {
    let store = ScriptedStore::new();
    let provider = RotatingProvider::with_gated_jwks(&TestKey::rs256());
    let session = saved_session_with(&store, provider.state_with_id_token()).await;
    let cancellation = CancellationHandle::new();
    let (refreshed, ()) = tokio::join!(refresh(&session, &provider, cancellation.clone()), async {
        provider.started.notified().await;
        cancellation.cancel();
    });

    assert!(matches!(
        refreshed,
        Err(StoredSessionError::Auth(AuthError::Cancelled))
    ));
    assert_eq!(provider.requests(), 0);
    assert_eq!(access_token(&session), "access-0");
    assert!(store.calls().is_empty());
}

#[tokio::test]
async fn a_save_failure_after_rotation_keeps_the_tokens_and_can_be_retried() {
    let store = ScriptedStore::new();
    let session = saved_session(&store).await;
    let provider = RotatingProvider::new();
    store.fail_next_save(StoreError::Unavailable);

    assert!(matches!(
        refresh(&session, &provider, CancellationHandle::new()).await,
        Err(StoredSessionError::RefreshedButNotSaved(
            StoreError::Unavailable
        ))
    ));
    assert_eq!(access_token(&session), "access-1");
    assert!(session.has_unsaved_changes());
    assert_eq!(
        store.saved_refresh_token().await.as_deref(),
        Some("refresh-0")
    );

    session.save().await.unwrap();
    assert!(!session.has_unsaved_changes());
    assert_eq!(
        store.saved_refresh_token().await.as_deref(),
        Some("refresh-1")
    );
    // The retry did not contact the provider.
    assert_eq!(provider.requests(), 1);
}

#[tokio::test]
async fn concurrent_refreshes_use_each_rotated_token_once() {
    let store = ScriptedStore::new();
    let session = saved_session(&store).await;
    let provider = RotatingProvider::gated(Method::POST);

    // Hold the first request, so that the second refresh starts meanwhile.
    let mut first = Box::pin(refresh(&session, &provider, CancellationHandle::new()));
    let mut second = Box::pin(refresh(&session, &provider, CancellationHandle::new()));
    assert!(is_pending(&mut first).await);
    assert!(is_pending(&mut second).await);
    assert_eq!(*provider.arrivals.lock().unwrap(), 1);

    provider.permits.add_permits(1);
    first.await.unwrap();
    assert_eq!(access_token(&session), "access-1");
    // The provider accepts only the rotated token here.
    provider.permits.add_permits(1);
    second.await.unwrap();
    assert_eq!(provider.requests(), 2);
    assert_eq!(access_token(&session), "access-2");
    assert_eq!(
        store.saved_refresh_token().await.as_deref(),
        Some("refresh-2")
    );
}

#[tokio::test]
async fn sign_out_interrupts_a_refresh_request_and_deletes_the_state() {
    let store = ScriptedStore::new();
    let session = saved_session(&store).await;
    let provider = RotatingProvider::gated(Method::POST);

    let (refreshed, signed_out) = tokio::join!(
        refresh(&session, &provider, CancellationHandle::new()),
        async {
            provider.started.notified().await;
            session.sign_out().await
        }
    );
    assert!(matches!(refreshed, Err(StoredSessionError::SignedOut)));
    signed_out.unwrap();
    assert_eq!(store.calls(), ["delete"]);
    assert!(store.saved().await.is_none());
}

#[tokio::test]
async fn sign_out_interrupts_validation_after_the_token_response() {
    let store = ScriptedStore::new();
    let session = saved_session(&store).await;
    let provider = RotatingProvider::with_gated_jwks(&TestKey::rs256());

    let (refreshed, signed_out) = tokio::join!(
        refresh(&session, &provider, CancellationHandle::new()),
        async {
            provider.started.notified().await;
            session.sign_out().await
        }
    );
    assert!(matches!(refreshed, Err(StoredSessionError::SignedOut)));
    signed_out.unwrap();
    assert_eq!(provider.requests(), 1);
    assert_eq!(store.calls(), ["delete"]);
    assert!(store.saved().await.is_none());
}

#[tokio::test]
async fn sign_out_waits_for_a_started_save_and_deletes_after_it() {
    let store = ScriptedStore::with_permits(0);
    let session = saved_session(&store).await;
    let provider = RotatingProvider::new();

    let (refreshed, ()) = tokio::join!(
        refresh(&session, &provider, CancellationHandle::new()),
        async {
            store.save_started.notified().await;
            let mut sign_out = Box::pin(session.sign_out());
            assert!(is_pending(&mut sign_out).await);
            // Signed out at once, but the delete has not started.
            assert!(matches!(
                session.state(),
                Err(StoredSessionError::SignedOut)
            ));
            assert_eq!(store.calls(), ["save"]);
            store.save_permits.add_permits(1);
            sign_out.await.unwrap();
        }
    );
    assert!(matches!(refreshed, Err(StoredSessionError::SignedOut)));
    assert_eq!(store.calls(), ["save", "delete"]);
    assert!(store.saved().await.is_none());
    assert!(!session.has_unsaved_changes());
}

#[tokio::test]
async fn a_signed_out_session_rejects_every_operation() {
    let store = ScriptedStore::new();
    let session = saved_session(&store).await;
    let provider = RotatingProvider::new();
    session.sign_out().await.unwrap();

    assert!(matches!(
        session.state(),
        Err(StoredSessionError::SignedOut)
    ));
    assert!(matches!(
        session.save().await,
        Err(StoredSessionError::SignedOut)
    ));
    assert!(matches!(
        refresh(&session, &provider, CancellationHandle::new()).await,
        Err(StoredSessionError::SignedOut)
    ));
    assert_eq!(provider.requests(), 0);
    assert_eq!(store.calls(), ["delete"]);
}

#[tokio::test]
async fn a_failed_delete_stays_signed_out_and_can_be_retried() {
    let store = ScriptedStore::new();
    let session = saved_session(&store).await;
    store.fail_next_delete(StoreError::Unavailable);

    assert!(matches!(
        session.sign_out().await,
        Err(StoredSessionError::Store(StoreError::Unavailable))
    ));
    assert!(matches!(
        session.save().await,
        Err(StoredSessionError::SignedOut)
    ));
    assert!(store.saved().await.is_some());

    session.sign_out().await.unwrap();
    assert!(store.saved().await.is_none());

    // Another call must not delete the entry of a later session.
    let next = StoredSession::create(store.clone(), KEY, initial_state()).unwrap();
    next.save().await.unwrap();
    session.sign_out().await.unwrap();
    assert!(store.saved().await.is_some());
}

#[tokio::test]
async fn cancelling_before_the_token_response_leaves_everything_unchanged() {
    let store = ScriptedStore::new();
    let session = saved_session(&store).await;

    // Before the call.
    let provider = RotatingProvider::new();
    let cancellation = CancellationHandle::new();
    cancellation.cancel();
    assert!(matches!(
        refresh(&session, &provider, cancellation).await,
        Err(StoredSessionError::Auth(AuthError::Cancelled))
    ));
    assert_eq!(provider.requests(), 0);

    // During the request.
    let provider = RotatingProvider::gated(Method::POST);
    let cancellation = CancellationHandle::new();
    let (refreshed, ()) = tokio::join!(refresh(&session, &provider, cancellation.clone()), async {
        provider.started.notified().await;
        cancellation.cancel();
    });
    assert!(matches!(
        refreshed,
        Err(StoredSessionError::Auth(AuthError::Cancelled))
    ));

    assert_eq!(access_token(&session), "access-0");
    assert!(store.calls().is_empty());
    // The session is still usable.
    let provider = RotatingProvider::new();
    refresh(&session, &provider, CancellationHandle::new())
        .await
        .unwrap();
}

#[tokio::test]
async fn cancelling_while_waiting_for_another_operation_returns_at_once() {
    let store = ScriptedStore::new();
    let session = saved_session(&store).await;
    let provider = RotatingProvider::new();
    let running = session.operation.lock().await;
    let cancellation = CancellationHandle::new();
    let mut waiting = Box::pin(refresh(&session, &provider, cancellation.clone()));
    assert!(is_pending(&mut waiting).await);

    cancellation.cancel();
    assert!(matches!(
        waiting.await,
        Err(StoredSessionError::Auth(AuthError::Cancelled))
    ));
    drop(running);
    assert_eq!(provider.requests(), 0);
}

#[tokio::test]
async fn cancelling_after_the_token_response_still_saves_the_tokens() {
    // During validation.
    let store = ScriptedStore::new();
    let session = saved_session(&store).await;
    let provider = RotatingProvider::with_gated_jwks(&TestKey::rs256());
    let cancellation = CancellationHandle::new();
    let (refreshed, ()) = tokio::join!(refresh(&session, &provider, cancellation.clone()), async {
        provider.started.notified().await;
        cancellation.cancel();
        tokio::task::yield_now().await;
        provider.permits.add_permits(1);
    });
    refreshed.unwrap();
    assert_eq!(
        store.saved_refresh_token().await.as_deref(),
        Some("refresh-1")
    );

    // During the save.
    let store = ScriptedStore::with_permits(0);
    let session = saved_session(&store).await;
    let provider = RotatingProvider::new();
    let cancellation = CancellationHandle::new();
    let (refreshed, ()) = tokio::join!(refresh(&session, &provider, cancellation.clone()), async {
        store.save_started.notified().await;
        cancellation.cancel();
        tokio::task::yield_now().await;
        store.save_permits.add_permits(1);
    });
    refreshed.unwrap();
    assert_eq!(
        store.saved_refresh_token().await.as_deref(),
        Some("refresh-1")
    );
}

/// A transport that cancels the handle it receives after each response.
struct CancellingTransport(RotatingProvider);

#[async_trait]
impl HttpTransport for CancellingTransport {
    async fn execute(
        &self,
        request: HttpRequest,
        cancellation: CancellationHandle,
    ) -> crate::Result<HttpResponse> {
        let response = self.0.execute(request, cancellation.clone()).await;
        cancellation.cancel();
        response
    }
}

#[tokio::test]
async fn a_transport_that_cancels_its_handle_does_not_sign_the_session_out() {
    let store = ScriptedStore::new();
    let session = saved_session(&store).await;
    let provider = RotatingProvider::with_gated_jwks(&TestKey::rs256());
    provider.permits.add_permits(1);
    let transport = CancellingTransport(provider);

    refresh(&session, &transport, CancellationHandle::new())
        .await
        .unwrap();
    assert_eq!(access_token(&session), "access-1");
    session.save().await.unwrap();
}

#[tokio::test]
async fn a_refresh_dropped_during_the_save_keeps_the_tokens_unsaved() {
    let store = ScriptedStore::with_permits(0);
    let session = saved_session(&store).await;
    let provider = RotatingProvider::new();
    let mut refreshing = Box::pin(refresh(&session, &provider, CancellationHandle::new()));
    assert!(is_pending(&mut refreshing).await);
    assert_eq!(store.calls(), ["save"]);
    drop(refreshing);

    assert_eq!(access_token(&session), "access-1");
    assert!(session.has_unsaved_changes());
    store.save_permits.add_permits(1);
    session.save().await.unwrap();
    assert_eq!(
        store.saved_refresh_token().await.as_deref(),
        Some("refresh-1")
    );
}

/// Fails each request with a scripted result.
struct FailingTransport(Mutex<Option<crate::Result<HttpResponse>>>);

#[async_trait]
impl HttpTransport for FailingTransport {
    async fn execute(
        &self,
        _request: HttpRequest,
        _cancellation: CancellationHandle,
    ) -> crate::Result<HttpResponse> {
        self.0.lock().unwrap().take().unwrap()
    }
}

#[tokio::test]
async fn refresh_error_output_leaves_out_provider_and_transport_text() {
    let provider_error = response(
        StatusCode::BAD_REQUEST,
        &json!({"error": "invalid_grant", "error_description": "bad token secret-refresh"}),
    );
    // The code is valid OAuth error text, but not a known code.
    let token_as_code = response(
        StatusCode::BAD_REQUEST,
        &json!({"error": "secret-refresh", "error_description": "secret-refresh"}),
    );
    for (result, debug, display) in [
        (
            Ok(token_as_code),
            "Auth(AuthorizationServer { code: \"unrecognized_error\", .. })",
            "authorization server returned error: unrecognized_error",
        ),
        (
            Ok(provider_error),
            "Auth(AuthorizationServer { code: \"invalid_grant\", .. })",
            "authorization server returned error: invalid_grant",
        ),
        (
            Err(AuthError::TransportFailure("sent secret-refresh".into())),
            "Auth(TransportFailure(<redacted>))",
            "HTTP transport failed",
        ),
    ] {
        let store = ScriptedStore::new();
        let session = saved_session(&store).await;
        let transport = FailingTransport(Mutex::new(Some(result)));
        let error = refresh(&session, &transport, CancellationHandle::new())
            .await
            .unwrap_err();
        assert_eq!(format!("{error:?}"), debug);
        assert_eq!(error.to_string(), display);
        // Error reporters also print the source.
        assert!(std::error::Error::source(&error).is_none());
        // The caller can still read the text on purpose.
        assert!(matches!(
            error,
            StoredSessionError::Auth(
                AuthError::AuthorizationServer { description: Some(text), .. }
                | AuthError::TransportFailure(text)
            ) if text.contains("secret-refresh")
        ));
    }
}

#[tokio::test]
async fn debug_and_error_output_contains_no_secrets() {
    let store = ScriptedStore::new();
    let session = saved_session(&store).await;
    assert_eq!(
        format!("{session:?}"),
        "StoredSession { signed_out: false, has_unsaved_changes: false, .. }"
    );
    store.fail_next_save(StoreError::ValueTooLarge);
    let provider = RotatingProvider::new();
    let error = refresh(&session, &provider, CancellationHandle::new())
        .await
        .unwrap_err();
    assert_eq!(format!("{error:?}"), "RefreshedButNotSaved(ValueTooLarge)");
    assert_eq!(
        error.to_string(),
        "tokens were refreshed but not saved: the value is too large for the store"
    );
    assert_eq!(
        format!("{session:?}"),
        "StoredSession { signed_out: false, has_unsaved_changes: true, .. }"
    );
}
