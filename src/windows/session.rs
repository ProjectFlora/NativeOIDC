//! A core stored session with the Windows request JSON on top. The ordering
//! rules stay in the core.

use std::{collections::BTreeMap, sync::Arc};

use serde::{de::IgnoredAny, Deserialize, Deserializer};

use crate::{
    AuthError, AuthenticationStateStore, CancellationHandle, HttpTransport, StoredSession,
    StoredSessionError,
};

use super::data::{
    ensure_unique_parameter_names, ConfigurationKind, EndpointSelection, WindowsOperationError,
    WindowsParameter,
};
use super::ops::build_configuration;

/// The refresh request of a stored session: the refresh request without
/// `state`, which the session supplies.
#[derive(Deserialize)]
pub(super) struct WindowsSessionRefreshRequest {
    #[serde(default)]
    pub(super) issuer: Option<String>,
    #[serde(default)]
    pub(super) authorization_endpoint: Option<String>,
    #[serde(default)]
    pub(super) token_endpoint: Option<String>,
    #[serde(default)]
    pub(super) jwks_uri: Option<String>,
    pub(super) client_id: String,
    /// Only detected, to reject a request that expects its own state to be
    /// refreshed. An explicit null counts as set.
    #[serde(default, deserialize_with = "present")]
    pub(super) state: Option<IgnoredAny>,
    #[serde(default)]
    pub(super) additional_parameters: Vec<WindowsParameter>,
    #[serde(default)]
    pub(super) trusted_audiences: Vec<String>,
}

/// Keeps an explicit null apart from a missing field.
fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<IgnoredAny>, D::Error> {
    IgnoredAny::deserialize(deserializer).map(Some)
}

#[derive(Debug, thiserror::Error)]
pub(super) enum WindowsSessionError {
    /// Prints without provider or transport text, like the core error.
    #[error(transparent)]
    Session(#[from] StoredSessionError),
    #[error(transparent)]
    Operation(WindowsOperationError),
}

impl From<WindowsOperationError> for WindowsSessionError {
    fn from(error: WindowsOperationError) -> Self {
        match error {
            WindowsOperationError::Core(error) => Self::Session(error.into()),
            error => Self::Operation(error),
        }
    }
}

impl From<AuthError> for WindowsSessionError {
    fn from(error: AuthError) -> Self {
        Self::Session(error.into())
    }
}

pub(super) struct WindowsSession {
    session: StoredSession,
    /// Cancelled on sign-out, to interrupt the discovery before a refresh.
    /// The core interrupts the refresh itself.
    signed_out: CancellationHandle,
}

impl WindowsSession {
    pub(super) fn create(
        store: Arc<dyn AuthenticationStateStore>,
        key: String,
        state_json: &str,
    ) -> Result<Self, WindowsSessionError> {
        // The parser's error is dropped because it can quote the input.
        let state = serde_json::from_str(state_json).map_err(|_| {
            AuthError::InvalidInput("state must be serialized authentication state")
        })?;
        Ok(Self::new(StoredSession::create(store, key, state)?))
    }

    pub(super) async fn restore(
        store: Arc<dyn AuthenticationStateStore>,
        key: String,
    ) -> Result<Option<Self>, WindowsSessionError> {
        Ok(StoredSession::restore(store, key).await?.map(Self::new))
    }

    fn new(session: StoredSession) -> Self {
        Self {
            session,
            signed_out: CancellationHandle::new(),
        }
    }

    pub(super) fn state_json(&self) -> Result<String, WindowsSessionError> {
        // The state has only JSON-compatible members, so serializing it does
        // not fail; the serializer's message is dropped anyway.
        serde_json::to_string(&*self.session.state()?)
            .map_err(|_| AuthError::InvalidInput("the state could not be serialized").into())
    }

    pub(super) fn has_unsaved_changes(&self) -> bool {
        self.session.has_unsaved_changes()
    }

    pub(super) async fn save(&self) -> Result<(), WindowsSessionError> {
        Ok(self.session.save().await?)
    }

    pub(super) async fn refresh(
        &self,
        request: WindowsSessionRefreshRequest,
        transport: &dyn HttpTransport,
        cancellation: CancellationHandle,
    ) -> Result<(), WindowsSessionError> {
        self.session.state()?;
        if cancellation.is_cancelled() {
            return Err(AuthError::Cancelled.into());
        }
        if request.state.is_some() {
            return Err(AuthError::InvalidInput(
                "state must not be set because the session supplies it",
            )
            .into());
        }
        ensure_unique_parameter_names(&request.additional_parameters)?;
        let endpoints = EndpointSelection {
            issuer: request.issuer.as_deref(),
            authorization_endpoint: request.authorization_endpoint.as_deref(),
            token_endpoint: request.token_endpoint.as_deref(),
            jwks_uri: request.jwks_uri.as_deref(),
            named_endpoint: None,
            trusted_audiences: request.trusted_audiences.as_slice(),
        };
        let configuration = tokio::select! {
            biased;
            _ = self.signed_out.cancelled() => return Err(StoredSessionError::SignedOut.into()),
            configuration = build_configuration(
                ConfigurationKind::Oidc,
                endpoints,
                transport,
                &cancellation,
            ) => configuration?,
        };
        let additional_parameters: BTreeMap<String, String> = request
            .additional_parameters
            .into_iter()
            .map(|parameter| (parameter.name, parameter.value))
            .collect();
        Ok(self
            .session
            .refresh(
                &configuration,
                &request.client_id,
                &additional_parameters,
                transport,
                cancellation,
            )
            .await?)
    }

    pub(super) async fn sign_out(&self) -> Result<(), WindowsSessionError> {
        self.signed_out.cancel();
        Ok(self.session.sign_out().await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HttpRequest, HttpResponse, InMemoryStateStore};
    use async_trait::async_trait;
    use http::{HeaderMap, StatusCode};
    use serde_json::{json, Value};
    use std::{future::Future, pin::pin, sync::Mutex};
    use tokio::sync::Notify;

    const KEY: &str = "account";

    /// Answers each request with the next response, or holds it when there
    /// is none, and records the request bodies.
    #[derive(Default)]
    struct TestTransport {
        responses: Mutex<Vec<(StatusCode, Value)>>,
        bodies: Mutex<Vec<String>>,
        held: Notify,
    }

    impl TestTransport {
        fn answering(status: StatusCode, body: Value) -> Self {
            Self {
                responses: Mutex::new(vec![(status, body)]),
                ..Self::default()
            }
        }
    }

    #[async_trait]
    impl HttpTransport for TestTransport {
        async fn execute(
            &self,
            request: HttpRequest,
            _: CancellationHandle,
        ) -> crate::Result<HttpResponse> {
            self.bodies
                .lock()
                .unwrap()
                .push(String::from_utf8(request.body).unwrap());
            let response = self.responses.lock().unwrap().pop();
            let Some((status, body)) = response else {
                self.held.notify_one();
                return std::future::pending().await;
            };
            Ok(HttpResponse {
                status,
                headers: HeaderMap::new(),
                body: serde_json::to_vec(&body).unwrap(),
            })
        }
    }

    fn state_json() -> String {
        json!({
            "token_response": {
                "access_token": "access-0",
                "token_type": "Bearer",
                "refresh_token": "refresh-0",
            },
        })
        .to_string()
    }

    fn session(store: &Arc<InMemoryStateStore>) -> WindowsSession {
        WindowsSession::create(store.clone(), KEY.to_owned(), &state_json()).unwrap()
    }

    fn request(fields: Value) -> WindowsSessionRefreshRequest {
        let mut request = json!({"client_id": "windows-client"});
        request
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        serde_json::from_value(request).unwrap()
    }

    fn explicit_request(fields: Value) -> WindowsSessionRefreshRequest {
        let mut endpoints = json!({
            "authorization_endpoint": "https://issuer.example/authorize",
            "token_endpoint": "https://issuer.example/token",
        });
        endpoints
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        request(endpoints)
    }

    async fn refresh_error(
        session: &WindowsSession,
        request: WindowsSessionRefreshRequest,
    ) -> WindowsSessionError {
        let transport = TestTransport::default();
        let error = session
            .refresh(request, &transport, CancellationHandle::new())
            .await
            .unwrap_err();
        assert!(transport.bodies.lock().unwrap().is_empty());
        error
    }

    #[tokio::test]
    async fn refresh_saves_the_new_state_and_restore_reads_it() {
        let store = Arc::new(InMemoryStateStore::new());
        let session = session(&store);
        assert!(session.has_unsaved_changes());
        session.save().await.unwrap();
        assert!(!session.has_unsaved_changes());

        let transport = TestTransport::answering(
            StatusCode::OK,
            json!({
                "access_token": "access-1",
                "token_type": "Bearer",
                "refresh_token": "refresh-1",
            }),
        );
        session
            .refresh(
                explicit_request(json!({
                    "additional_parameters": [{"name": "resource", "value": "api"}],
                })),
                &transport,
                CancellationHandle::new(),
            )
            .await
            .unwrap();
        let body = transport.bodies.lock().unwrap().pop().unwrap();
        assert!(body.contains("refresh_token=refresh-0"), "{body}");
        assert!(body.contains("resource=api"), "{body}");

        let restored = WindowsSession::restore(store.clone(), KEY.to_owned())
            .await
            .unwrap()
            .unwrap();
        let state: Value = serde_json::from_str(&restored.state_json().unwrap()).unwrap();
        assert_eq!(state["token_response"]["refresh_token"], "refresh-1");
        assert_eq!(
            restored.state_json().unwrap(),
            session.state_json().unwrap()
        );

        session.sign_out().await.unwrap();
        assert!(WindowsSession::restore(store, KEY.to_owned())
            .await
            .unwrap()
            .is_none());
    }

    #[test]
    fn create_reports_invalid_state_without_its_content() {
        let store = Arc::new(InMemoryStateStore::new());
        let error = WindowsSession::create(store, KEY.to_owned(), r#""secret-token""#)
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            "invalid input: state must be serialized authentication state"
        );
        assert!(!format!("{error:?}").contains("secret-token"));
    }

    #[tokio::test]
    async fn invalid_refresh_requests_send_nothing() {
        let session = session(&Arc::new(InMemoryStateStore::new()));

        for state in [json!({"token_response": {}}), Value::Null] {
            let with_state = explicit_request(json!({"state": state}));
            assert_eq!(
                refresh_error(&session, with_state).await.to_string(),
                "invalid input: state must not be set because the session supplies it"
            );
        }

        let duplicates = explicit_request(json!({"additional_parameters": [
            {"name": "resource", "value": "1"},
            {"name": "resource", "value": "2"},
        ]}));
        assert!(matches!(
            refresh_error(&session, duplicates).await,
            WindowsSessionError::Operation(WindowsOperationError::DuplicateParameter)
        ));

        assert!(matches!(
            refresh_error(&session, request(json!({}))).await,
            WindowsSessionError::Operation(WindowsOperationError::InvalidIssuer)
        ));

        let cancellation = CancellationHandle::new();
        cancellation.cancel();
        let cancelled = session
            .refresh(
                explicit_request(json!({})),
                &TestTransport::default(),
                cancellation,
            )
            .await;
        assert!(matches!(
            cancelled,
            Err(WindowsSessionError::Session(StoredSessionError::Auth(
                AuthError::Cancelled
            )))
        ));
    }

    #[tokio::test]
    async fn refresh_errors_leave_out_provider_text() {
        let session = session(&Arc::new(InMemoryStateStore::new()));
        let transport = TestTransport::answering(
            StatusCode::BAD_REQUEST,
            json!({"error": "secret-code", "error_description": "secret-text"}),
        );
        let error = session
            .refresh(
                explicit_request(json!({})),
                &transport,
                CancellationHandle::new(),
            )
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "authorization server returned error: unrecognized_error"
        );
        assert!(!format!("{error:?}").contains("secret"));
    }

    #[tokio::test]
    async fn sign_out_interrupts_discovery() {
        let session = session(&Arc::new(InMemoryStateStore::new()));
        let transport = TestTransport::default();
        let mut refresh = pin!(session.refresh(
            request(json!({"issuer": "https://issuer.example"})),
            &transport,
            CancellationHandle::new(),
        ));
        std::future::poll_fn(|context| {
            assert!(refresh.as_mut().poll(context).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        transport.held.notified().await;

        session.sign_out().await.unwrap();
        assert!(matches!(
            refresh.await,
            Err(WindowsSessionError::Session(StoredSessionError::SignedOut))
        ));
        assert!(matches!(
            refresh_error(&session, explicit_request(json!({}))).await,
            WindowsSessionError::Session(StoredSessionError::SignedOut)
        ));
        assert!(!session.has_unsaved_changes());
    }
}
