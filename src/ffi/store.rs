//! UniFFI facade of the optional authentication state store.

use std::{collections::BTreeMap, sync::Arc};

use async_trait::async_trait;

use super::{
    ensure_unique_parameter_names, FfiAuthenticationState, FfiCancellationHandle, FfiError,
    FfiIdTokenClaims, FfiParameter, FfiServiceConfiguration, FfiTokenResponse, NativeHttpTransport,
    NativeTransport,
};
use crate::{
    store::printable_error_code, AuthError, AuthenticationStateStore, InMemoryStateStore,
    StoreConformanceError, StoreError, StoredSession, StoredSessionError,
};

/// Errors that a host-supplied store reports.
///
/// The variants carry no message, so that a store cannot pass a stored value
/// into an error text or a log. Any other error or exception that a store
/// throws becomes `Other`, without its message.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error, uniffi::Error)]
pub enum FfiStoreError {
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

impl From<uniffi::UnexpectedUniFFICallbackError> for FfiStoreError {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        // The reason is dropped because it can contain the stored value.
        Self::Other
    }
}

impl From<StoreError> for FfiStoreError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Unavailable => Self::Unavailable,
            StoreError::AccessDenied => Self::AccessDenied,
            StoreError::ValueTooLarge => Self::ValueTooLarge,
            StoreError::Other => Self::Other,
        }
    }
}

impl From<FfiStoreError> for StoreError {
    fn from(error: FfiStoreError) -> Self {
        match error {
            FfiStoreError::Unavailable => Self::Unavailable,
            FfiStoreError::AccessDenied => Self::AccessDenied,
            FfiStoreError::ValueTooLarge => Self::ValueTooLarge,
            FfiStoreError::Other => Self::Other,
        }
    }
}

/// Storage for serialized authentication state, supplied by the host.
///
/// The library ships no persistent implementation. The host chooses the
/// store and remains responsible for its security: the value contains tokens,
/// so an implementation must use protected storage, and must never log a
/// value or fall back to unprotected storage silently.
///
/// `key` is an opaque string chosen by the host. `serialized_state` is the
/// JSON text that `FfiAuthenticationState.to_json` produces; a store must
/// return it unchanged and must not interpret it.
///
/// For one key, calls must take effect in the order they start, even when the
/// caller abandons a call. Otherwise, a save that was abandoned could write
/// the state back after a later delete.
#[uniffi::export(rust, foreign)]
#[async_trait]
pub trait NativeAuthenticationStateStore: Send + Sync {
    /// Returns the value saved for `key`, or no value when there is no entry.
    /// A missing entry is a normal result, not an error.
    async fn load(&self, key: String) -> std::result::Result<Option<String>, FfiStoreError>;

    /// Saves the value for `key`, replacing any existing entry. When this
    /// fails, the existing entry must stay unchanged.
    async fn save(
        &self,
        key: String,
        serialized_state: String,
    ) -> std::result::Result<(), FfiStoreError>;

    /// Deletes the entry for `key`. Succeeds when there is no entry.
    async fn delete(&self, key: String) -> std::result::Result<(), FfiStoreError>;
}

/// Lets the core call a store that the host supplied.
struct NativeStore {
    inner: Arc<dyn NativeAuthenticationStateStore>,
}

#[async_trait]
impl AuthenticationStateStore for NativeStore {
    async fn load(&self, key: &str) -> std::result::Result<Option<String>, StoreError> {
        Ok(self.inner.load(key.to_owned()).await?)
    }

    async fn save(&self, key: &str, serialized_state: &str) -> std::result::Result<(), StoreError> {
        Ok(self
            .inner
            .save(key.to_owned(), serialized_state.to_owned())
            .await?)
    }

    async fn delete(&self, key: &str) -> std::result::Result<(), StoreError> {
        Ok(self.inner.delete(key.to_owned()).await?)
    }
}

#[async_trait]
impl NativeAuthenticationStateStore for InMemoryStateStore {
    async fn load(&self, key: String) -> std::result::Result<Option<String>, FfiStoreError> {
        Ok(AuthenticationStateStore::load(self, &key).await?)
    }

    async fn save(
        &self,
        key: String,
        serialized_state: String,
    ) -> std::result::Result<(), FfiStoreError> {
        Ok(AuthenticationStateStore::save(self, &key, &serialized_state).await?)
    }

    async fn delete(&self, key: String) -> std::result::Result<(), FfiStoreError> {
        Ok(AuthenticationStateStore::delete(self, &key).await?)
    }
}

/// Creates a store that keeps its entries in memory, for tests.
///
/// It does not persist or encrypt anything: the entries are lost when the
/// store is released or the process ends.
#[uniffi::export]
pub fn new_in_memory_state_store() -> Arc<dyn NativeAuthenticationStateStore> {
    Arc::new(InMemoryStateStore::new())
}

/// A failed check of `check_state_store_conformance`.
///
/// `check` describes the expected behavior. The error contains neither a
/// value nor a key.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error, uniffi::Error)]
pub enum FfiStoreConformanceError {
    /// The store returned a result that the contract does not allow.
    #[error("store conformance check failed: {check}")]
    UnexpectedResult {
        /// The behavior that the store did not show.
        check: String,
    },
    /// The store returned an error where the contract requires success.
    #[error("store conformance check failed: {check}: {error}")]
    StoreFailed {
        /// The behavior that the store did not show.
        check: String,
        /// The error that the store returned.
        error: FfiStoreError,
    },
}

impl From<StoreConformanceError> for FfiStoreConformanceError {
    fn from(error: StoreConformanceError) -> Self {
        match error {
            StoreConformanceError::UnexpectedResult { check } => Self::UnexpectedResult {
                check: check.to_owned(),
            },
            StoreConformanceError::StoreFailed { check, error } => Self::StoreFailed {
                check: check.to_owned(),
                error: error.into(),
            },
        }
    }
}

/// Checks a store against the `NativeAuthenticationStateStore` contract.
///
/// Intended for the tests of store authors. The checks write made-up values
/// to two keys that start with `key_prefix`, and delete both entries at the
/// end, also after a failed check. Use a prefix that no real entry uses.
///
/// The check for an abandoned save reads once, directly after the delete, so
/// it cannot detect a write that lands later. Test that order separately,
/// with a test of your backend that controls when the pending write
/// completes.
///
/// The checks cannot show that a store persists its entries, protects them,
/// or keeps values out of logs. Test persistence by loading an entry from a
/// new store instance, and review the rest.
#[uniffi::export]
pub async fn check_state_store_conformance(
    store: Arc<dyn NativeAuthenticationStateStore>,
    key_prefix: String,
) -> std::result::Result<(), FfiStoreConformanceError> {
    Ok(crate::check_state_store_conformance(&NativeStore { inner: store }, &key_prefix).await?)
}

/// Errors of `FfiStoredSession` operations.
///
/// Text that a provider or a transport chose can contain a token. Therefore,
/// the `error` of `Auth` does not carry the transport's diagnostic message,
/// and an OAuth error code that is not a standard one is replaced with
/// `unrecognized_error`. A transport that needs its message for diagnostics
/// must record it on its own, without secrets. The provider's error
/// description is available only as the `description` of the nested error; the
/// string forms and the Kotlin `message` of this error leave it out.
#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi::export(Debug, Display)]
pub enum FfiStoredSessionError {
    /// An input was invalid, or the refresh failed. The state is unchanged.
    #[error("{error}")]
    Auth {
        /// The reason, without untrusted text except a description.
        error: FfiError,
    },
    /// The store failed to load, save, or delete the state.
    #[error("authentication state store failed: {error}")]
    Store {
        /// The error that the store returned.
        error: FfiStoreError,
    },
    /// The refresh succeeded, but saving the new state failed. The session
    /// holds the new tokens and they can be used. The provider may have
    /// invalidated the refresh token in the store, so retry with `save`,
    /// which does not refresh again.
    #[error("tokens were refreshed but not saved: {error}")]
    RefreshedButNotSaved {
        /// The error that the store returned.
        error: FfiStoreError,
    },
    /// The stored value is not serialized authentication state. The entry is
    /// left in the store; the host decides whether to delete it.
    #[error("the stored authentication state is invalid")]
    InvalidStoredState,
    /// The session was signed out before or during the operation.
    #[error("the session is signed out")]
    SignedOut,
}

/// Converts an error for `FfiStoredSessionError::Auth`, without the text that
/// a transport or a provider can put in the fields that UniFFI prints.
///
/// The Kotlin `message` of the outer error prints the nested error, so
/// redacting only the outer `Debug` and `Display` forms is not enough.
/// `FfiError` prints no description, so the description is kept.
fn without_untrusted_text(error: AuthError) -> FfiError {
    match error {
        AuthError::TransportFailure(_) => AuthError::Transport.into(),
        AuthError::AuthorizationServer { code, description } => FfiError::AuthorizationServer {
            code: printable_error_code(&code).to_owned(),
            description,
        },
        AuthError::ClientRegistrationServer { code, description } => {
            FfiError::ClientRegistrationServer {
                code: printable_error_code(&code).to_owned(),
                description,
            }
        }
        error => error.into(),
    }
}

impl From<StoredSessionError> for FfiStoredSessionError {
    fn from(error: StoredSessionError) -> Self {
        match error {
            StoredSessionError::Auth(error) => Self::Auth {
                error: without_untrusted_text(error),
            },
            StoredSessionError::Store(error) => Self::Store {
                error: error.into(),
            },
            StoredSessionError::RefreshedButNotSaved(error) => Self::RefreshedButNotSaved {
                error: error.into(),
            },
            StoredSessionError::InvalidStoredState => Self::InvalidStoredState,
            StoredSessionError::SignedOut => Self::SignedOut,
        }
    }
}

/// Authentication state bound to an entry in a host-supplied store.
///
/// The session decides when the store is called: `refresh` saves the new
/// state after every success, and `sign_out` deletes it. These operations and
/// `save` run one at a time, so a refresh that finishes late cannot write the
/// state back after sign-out.
///
/// Use only one session for a key at a time. Sessions and processes that
/// share a key are not coordinated. After a sign-out, create the next session
/// for the key only when `sign_out` has succeeded.
#[derive(uniffi::Object)]
pub struct FfiStoredSession {
    inner: StoredSession,
}

/// Loads the state saved for `key`, or returns no session when there is no
/// entry.
///
/// Accepts the JSON text that a host saved with
/// `FfiAuthenticationState.to_json`. This does not contact the provider.
#[uniffi::export]
pub async fn restore_stored_session(
    store: Arc<dyn NativeAuthenticationStateStore>,
    key: String,
) -> std::result::Result<Option<Arc<FfiStoredSession>>, FfiStoredSessionError> {
    let inner = StoredSession::restore(Arc::new(NativeStore { inner: store }), key).await?;
    Ok(inner.map(|inner| Arc::new(FfiStoredSession { inner })))
}

#[uniffi::export]
impl FfiStoredSession {
    /// Binds a copy of new state, for example after an authorization, to a
    /// store entry.
    ///
    /// This does not call the store: call `save` next. If that fails, the
    /// session still holds the tokens and the save can be retried. From here
    /// on use only the session: it and `state` do not follow each other's
    /// refreshes.
    #[uniffi::constructor]
    pub async fn create(
        store: Arc<dyn NativeAuthenticationStateStore>,
        key: String,
        state: Arc<FfiAuthenticationState>,
    ) -> std::result::Result<Arc<Self>, FfiStoredSessionError> {
        let state = state.inner.lock().await.clone();
        let inner = StoredSession::create(Arc::new(NativeStore { inner: store }), key, state)?;
        Ok(Arc::new(Self { inner }))
    }

    /// Returns the current token response. Does not wait for a running
    /// refresh. Fails with `SignedOut` after a sign-out.
    pub fn token_response(&self) -> std::result::Result<FfiTokenResponse, FfiStoredSessionError> {
        Ok(FfiTokenResponse::from(self.inner.state()?.token_response()))
    }

    /// Returns the claims of the validated ID Token, or no value when the
    /// state has no readable ID Token.
    pub fn id_token_claims(
        &self,
    ) -> std::result::Result<Option<FfiIdTokenClaims>, FfiStoredSessionError> {
        Ok(self
            .inner
            .state()?
            .id_token_claims()
            .map(FfiIdTokenClaims::from))
    }

    /// Returns access-token expiration as Unix time, if known.
    pub fn expires_at(&self) -> std::result::Result<Option<u64>, FfiStoredSessionError> {
        Ok(self.inner.state()?.expires_at())
    }

    /// Returns whether the access token has expired at the supplied Unix
    /// time, if its expiration is known.
    pub fn is_expired_at(
        &self,
        unix_time_seconds: u64,
    ) -> std::result::Result<Option<bool>, FfiStoredSessionError> {
        Ok(self.inner.state()?.is_expired_at(unix_time_seconds))
    }

    /// Returns whether the session holds state that the store does not have.
    pub fn has_unsaved_changes(&self) -> bool {
        self.inner.has_unsaved_changes()
    }

    /// Saves the current state, without refreshing it.
    ///
    /// Call this after `create`, and to retry after `RefreshedButNotSaved`.
    pub async fn save(&self) -> std::result::Result<(), FfiStoredSessionError> {
        Ok(self.inner.save().await?)
    }

    /// Refreshes the tokens and saves the new state.
    ///
    /// Concurrent calls run one after another, and each sends its own
    /// request with the refresh token that the previous one left.
    ///
    /// `cancellation` applies until the token response is received. The
    /// provider may have rotated the refresh token by then, so validation and
    /// saving are completed even when the caller cancels. For the same
    /// reason, use `cancellation` instead of cancelling the calling coroutine
    /// or task: that can abandon the call before the new tokens are saved.
    ///
    /// When the refresh itself fails, the state and the store are unchanged.
    /// When only saving fails, the error is `RefreshedButNotSaved`.
    pub async fn refresh(
        &self,
        configuration: Arc<FfiServiceConfiguration>,
        client_id: String,
        additional_parameters: Vec<FfiParameter>,
        transport: Arc<dyn NativeHttpTransport>,
        cancellation: Arc<FfiCancellationHandle>,
    ) -> std::result::Result<(), FfiStoredSessionError> {
        ensure_unique_parameter_names(&additional_parameters)
            .map_err(|error| FfiStoredSessionError::Auth { error })?;
        let additional_parameters: BTreeMap<_, _> = additional_parameters
            .into_iter()
            .map(|parameter| (parameter.name, parameter.value))
            .collect();
        self.inner
            .refresh(
                &configuration.inner,
                &client_id,
                &additional_parameters,
                &NativeTransport { inner: transport },
                cancellation.inner.clone(),
            )
            .await?;
        Ok(())
    }

    /// Signs out locally: drops the tokens and deletes the store entry.
    ///
    /// The session is signed out at once, and a running refresh is
    /// interrupted. A save that has already reached the store is waited for,
    /// so that the delete comes last.
    ///
    /// When deleting fails, the session stays signed out and the entry may
    /// still exist: call this again to retry. After a success, further calls
    /// do nothing.
    ///
    /// This does not contact the provider. To revoke the tokens or end the
    /// provider session, read `token_response` first.
    pub async fn sign_out(&self) -> std::result::Result<(), FfiStoredSessionError> {
        Ok(self.inner.sign_out().await?)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::ffi::{FfiHttpRequest, FfiHttpResponse};

    const STATE: &str = r#"{"token_response":{"access_token":"access-0","token_type":"Bearer","refresh_token":"refresh-0"}}"#;

    /// Answers every request with a rotated refresh token.
    struct RotatingTransport;

    #[async_trait]
    impl NativeHttpTransport for RotatingTransport {
        async fn execute(
            &self,
            _request: FfiHttpRequest,
            _cancellation: Arc<FfiCancellationHandle>,
        ) -> std::result::Result<FfiHttpResponse, FfiError> {
            Ok(FfiHttpResponse {
                status: 200,
                headers: vec![],
                body: br#"{"access_token":"access-1","token_type":"Bearer","refresh_token":"refresh-1","expires_in":60}"#
                    .to_vec(),
            })
        }
    }

    /// A host store that fails every call while an error is set.
    struct HostStore {
        inner: InMemoryStateStore,
        error: Mutex<Option<FfiStoreError>>,
    }

    impl HostStore {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                inner: InMemoryStateStore::new(),
                error: Mutex::new(None),
            })
        }

        fn set_error(&self, error: Option<FfiStoreError>) {
            *self.error.lock().unwrap() = error;
        }

        fn check(&self) -> std::result::Result<(), FfiStoreError> {
            match *self.error.lock().unwrap() {
                Some(error) => Err(error),
                None => Ok(()),
            }
        }
    }

    #[async_trait]
    impl NativeAuthenticationStateStore for HostStore {
        async fn load(&self, key: String) -> std::result::Result<Option<String>, FfiStoreError> {
            self.check()?;
            NativeAuthenticationStateStore::load(&self.inner, key).await
        }

        async fn save(
            &self,
            key: String,
            serialized_state: String,
        ) -> std::result::Result<(), FfiStoreError> {
            self.check()?;
            NativeAuthenticationStateStore::save(&self.inner, key, serialized_state).await
        }

        async fn delete(&self, key: String) -> std::result::Result<(), FfiStoreError> {
            self.check()?;
            NativeAuthenticationStateStore::delete(&self.inner, key).await
        }
    }

    fn configuration() -> Arc<FfiServiceConfiguration> {
        FfiServiceConfiguration::new(
            "https://issuer.example/authorize".into(),
            "https://issuer.example/token".into(),
        )
        .unwrap()
    }

    async fn refresh(
        session: &FfiStoredSession,
        additional_parameters: Vec<FfiParameter>,
    ) -> std::result::Result<(), FfiStoredSessionError> {
        session
            .refresh(
                configuration(),
                "native-client".into(),
                additional_parameters,
                Arc::new(RotatingTransport),
                FfiCancellationHandle::new(),
            )
            .await
    }

    #[tokio::test]
    async fn stored_session_saves_restores_refreshes_and_signs_out() {
        let store = new_in_memory_state_store();
        assert!(restore_stored_session(store.clone(), "account".into())
            .await
            .unwrap()
            .is_none());

        let state = FfiAuthenticationState::from_json(STATE.into()).unwrap();
        let session = FfiStoredSession::create(store.clone(), "account".into(), state)
            .await
            .unwrap();
        assert!(session.has_unsaved_changes());
        session.save().await.unwrap();
        assert!(!session.has_unsaved_changes());
        assert_eq!(session.expires_at().unwrap(), None);
        assert_eq!(session.is_expired_at(0).unwrap(), None);
        assert!(session.id_token_claims().unwrap().is_none());

        refresh(&session, vec![]).await.unwrap();
        let restored = restore_stored_session(store.clone(), "account".into())
            .await
            .unwrap()
            .unwrap();
        for session in [&session, &restored] {
            let tokens = session.token_response().unwrap();
            assert_eq!(tokens.access_token, "access-1");
            assert_eq!(tokens.refresh_token.as_deref(), Some("refresh-1"));
            assert_eq!(session.is_expired_at(0).unwrap(), Some(false));
        }

        session.sign_out().await.unwrap();
        assert!(matches!(
            session.token_response(),
            Err(FfiStoredSessionError::SignedOut)
        ));
        assert_eq!(store.load("account".into()).await.unwrap(), None);
    }

    #[tokio::test]
    async fn store_errors_reach_the_caller_for_each_operation() {
        for error in [
            FfiStoreError::Unavailable,
            FfiStoreError::AccessDenied,
            FfiStoreError::ValueTooLarge,
            FfiStoreError::Other,
        ] {
            let store = HostStore::new();
            let state = FfiAuthenticationState::from_json(STATE.into()).unwrap();
            let session = FfiStoredSession::create(store.clone(), "account".into(), state)
                .await
                .unwrap();
            store.set_error(Some(error));
            assert!(matches!(
                restore_stored_session(store.clone(), "account".into()).await,
                Err(FfiStoredSessionError::Store { error: actual }) if actual == error
            ));
            assert!(matches!(
                session.save().await,
                Err(FfiStoredSessionError::Store { error: actual }) if actual == error
            ));
            assert!(matches!(
                refresh(&session, vec![]).await,
                Err(FfiStoredSessionError::RefreshedButNotSaved { error: actual })
                    if actual == error
            ));
            assert_eq!(session.token_response().unwrap().access_token, "access-1");
            assert!(matches!(
                session.sign_out().await,
                Err(FfiStoredSessionError::Store { error: actual }) if actual == error
            ));
            store.set_error(None);
            session.sign_out().await.unwrap();
        }
    }

    #[tokio::test]
    async fn invalid_input_and_stored_data_are_reported() {
        let store = HostStore::new();
        NativeAuthenticationStateStore::save(&*store, "account".into(), "secret".into())
            .await
            .unwrap();
        assert!(matches!(
            restore_stored_session(store.clone(), "account".into()).await,
            Err(FfiStoredSessionError::InvalidStoredState)
        ));

        let state = FfiAuthenticationState::from_json(STATE.into()).unwrap();
        let session = FfiStoredSession::create(store, "other".into(), state)
            .await
            .unwrap();
        let parameter = || FfiParameter {
            name: "resource".into(),
            value: "value".into(),
        };
        assert!(matches!(
            refresh(&session, vec![parameter(), parameter()]).await,
            Err(FfiStoredSessionError::Auth {
                error: FfiError::InvalidInput(_)
            })
        ));
        assert_eq!(session.token_response().unwrap().access_token, "access-0");
    }

    #[test]
    fn an_unexpected_callback_error_loses_its_message() {
        let error = FfiStoreError::from(uniffi::UnexpectedUniFFICallbackError::new("secret"));
        assert_eq!(error, FfiStoreError::Other);
        assert!(!format!("{error:?} {error}").contains("secret"));
    }

    #[test]
    fn session_error_string_forms_redact_provider_and_transport_text() {
        for (code, printed) in [
            ("invalid_grant", "invalid_grant"),
            ("secret-code", "unrecognized_error"),
        ] {
            for (error, server) in [
                (
                    AuthError::AuthorizationServer {
                        code: code.into(),
                        description: Some("secret provider text".into()),
                    },
                    "authorization server",
                ),
                (
                    AuthError::ClientRegistrationServer {
                        code: code.into(),
                        description: Some("secret provider text".into()),
                    },
                    "client registration server",
                ),
            ] {
                let error = FfiStoredSessionError::from(StoredSessionError::Auth(error));
                assert_eq!(
                    error.to_string(),
                    format!("{server} returned error: {printed}")
                );
                let debug = format!("{error:?}");
                assert!(debug.contains(printed));
                assert!(!debug.contains("secret"));
            }
        }

        let error = FfiStoredSessionError::from(StoredSessionError::Auth(
            AuthError::TransportFailure("secret diagnostic".into()),
        ));
        assert!(!format!("{error:?} {error}").contains("secret"));
        // Kotlin prints the nested error itself, so it must be clean too.
        assert!(matches!(
            error,
            FfiStoredSessionError::Auth {
                error: FfiError::TransportFailure(message)
            } if message == "HTTP transport failed"
        ));
        let error = FfiStoredSessionError::RefreshedButNotSaved {
            error: FfiStoreError::Unavailable,
        };
        assert_eq!(
            format!("{error:?}"),
            "RefreshedButNotSaved { error: Unavailable }"
        );
    }

    #[tokio::test]
    async fn conformance_checks_run_through_the_native_trait() {
        assert_eq!(
            check_state_store_conformance(new_in_memory_state_store(), "test".into()).await,
            Ok(())
        );

        let store = HostStore::new();
        store.set_error(Some(FfiStoreError::AccessDenied));
        assert_eq!(
            check_state_store_conformance(store, "test".into()).await,
            Err(FfiStoreConformanceError::StoreFailed {
                check: "deleting a missing entry succeeds".into(),
                error: FfiStoreError::AccessDenied,
            })
        );
        assert_eq!(
            FfiStoreConformanceError::from(StoreConformanceError::UnexpectedResult {
                check: "a saved value loads unchanged",
            })
            .to_string(),
            "store conformance check failed: a saved value loads unchanged"
        );
    }
}
