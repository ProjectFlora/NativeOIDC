use std::{
    collections::BTreeMap,
    fmt,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use super::{AuthenticationStateStore, StoreError};
use crate::{
    AuthError, AuthenticationState, CancellationHandle, HttpTransport, ServiceConfiguration,
};

/// Errors of [`StoredSession`] operations.
///
/// The `Debug` and `Display` forms leave out text that a provider or a
/// transport chose, because it can contain a token: the error description,
/// the transport's diagnostic message, and an error code that is not a
/// standard one, which prints as `unrecognized_error`. Match [`Self::Auth`]
/// to read them.
#[derive(thiserror::Error)]
#[non_exhaustive]
pub enum StoredSessionError {
    /// An input was invalid, or the refresh failed. The state is unchanged,
    /// but the provider may have invalidated its refresh token: see
    /// [`StoredSession::refresh`].
    #[error("{}", RedactedAuthError(.0))]
    Auth(AuthError),
    /// The store failed to load, save, or delete the state.
    #[error("authentication state store failed: {0}")]
    Store(StoreError),
    /// The refresh succeeded, but saving the new state failed.
    ///
    /// The session holds the new tokens and they can be used. The provider
    /// may have invalidated the refresh token in the store, so retry with
    /// [`StoredSession::save`], which does not refresh again.
    #[error("tokens were refreshed but not saved: {0}")]
    RefreshedButNotSaved(StoreError),
    /// The stored value is not serialized authentication state. The entry is
    /// left in the store; the host decides whether to delete it.
    #[error("the stored authentication state is invalid")]
    InvalidStoredState,
    /// The session was signed out before or during the operation.
    #[error("the session is signed out")]
    SignedOut,
}

// Not `#[from]`, which would also expose the unredacted error as the source
// that error reporters print.
impl From<AuthError> for StoredSessionError {
    fn from(error: AuthError) -> Self {
        Self::Auth(error)
    }
}

impl fmt::Debug for StoredSessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auth(error) => f
                .debug_tuple("Auth")
                .field(&RedactedAuthError(error))
                .finish(),
            Self::Store(error) => f.debug_tuple("Store").field(error).finish(),
            Self::RefreshedButNotSaved(error) => {
                f.debug_tuple("RefreshedButNotSaved").field(error).finish()
            }
            Self::InvalidStoredState => f.write_str("InvalidStoredState"),
            Self::SignedOut => f.write_str("SignedOut"),
        }
    }
}

/// Returns a standard OAuth error code unchanged, and `unrecognized_error` for
/// any other code.
///
/// The parser checks only the character set of a code, so a provider can put
/// any text there, including a token.
pub(crate) fn printable_error_code(code: &str) -> &str {
    match code {
        // RFC 6749, sections 4.1.2.1 and 5.2.
        "access_denied"
        | "invalid_client"
        | "invalid_grant"
        | "invalid_request"
        | "invalid_scope"
        | "server_error"
        | "temporarily_unavailable"
        | "unauthorized_client"
        | "unsupported_grant_type"
        // OpenID Connect Core 1.0, section 3.1.2.6.
        | "account_selection_required"
        | "consent_required"
        | "interaction_required"
        | "login_required"
        // RFC 8707 and RFC 9449.
        | "invalid_target"
        | "invalid_dpop_proof"
        | "use_dpop_nonce" => code,
        _ => "unrecognized_error",
    }
}

/// Formats an error without the text that a provider or a transport chose.
struct RedactedAuthError<'a>(&'a AuthError);

impl fmt::Display for RedactedAuthError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            AuthError::AuthorizationServer { code, .. } => write!(
                f,
                "authorization server returned error: {}",
                printable_error_code(code)
            ),
            AuthError::ClientRegistrationServer { code, .. } => write!(
                f,
                "client registration server returned error: {}",
                printable_error_code(code)
            ),
            AuthError::TransportFailure(_) => fmt::Display::fmt(&AuthError::Transport, f),
            // The other messages are fixed texts or a status code.
            error => fmt::Display::fmt(error, f),
        }
    }
}

impl fmt::Debug for RedactedAuthError<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            AuthError::AuthorizationServer { code, .. } => f
                .debug_struct("AuthorizationServer")
                .field("code", &printable_error_code(code))
                .finish_non_exhaustive(),
            AuthError::ClientRegistrationServer { code, .. } => f
                .debug_struct("ClientRegistrationServer")
                .field("code", &printable_error_code(code))
                .finish_non_exhaustive(),
            AuthError::TransportFailure(_) => f.write_str("TransportFailure(<redacted>)"),
            error => fmt::Debug::fmt(error, f),
        }
    }
}

struct SessionState {
    /// `None` once the session is signed out.
    current: Option<Arc<AuthenticationState>>,
    unsaved: bool,
    deleted: bool,
}

/// Authentication state bound to an entry in a host-supplied store.
///
/// The session decides when the store is called: [`Self::refresh`] saves the
/// new state after every success, and [`Self::sign_out`] deletes it. These
/// operations and [`Self::save`] run one at a time, so a refresh that finishes
/// late cannot write the state back after sign-out.
///
/// Use only one session for a key at a time. Sessions and processes that
/// share a key are not coordinated. After a sign-out, create the next session
/// for the key only when [`Self::sign_out`] has succeeded.
///
/// ```
/// use std::sync::Arc;
///
/// use native_oidc::{InMemoryStateStore, StoredSession};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// // For tests only: a real host supplies its own secure store.
/// let store = Arc::new(InMemoryStateStore::new());
/// let session = StoredSession::restore(store, "account").await?;
/// assert!(session.is_none()); // Nothing is saved, so the user signs in.
/// # Ok(())
/// # }
/// ```
pub struct StoredSession {
    store: Arc<dyn AuthenticationStateStore>,
    key: String,
    /// Held while an operation may change the state or call the store.
    operation: tokio::sync::Mutex<()>,
    /// Never held across an await, so readers do not wait for an operation.
    state: Mutex<SessionState>,
    /// Cancelled on sign-out, to interrupt a running refresh.
    signed_out: CancellationHandle,
}

impl StoredSession {
    /// Binds new state, for example after an authorization, to a store entry.
    ///
    /// This does not call the store: call [`Self::save`] next. If that fails,
    /// the session still holds the tokens and the save can be retried.
    pub fn create(
        store: Arc<dyn AuthenticationStateStore>,
        key: impl Into<String>,
        state: AuthenticationState,
    ) -> Result<Self, StoredSessionError> {
        Self::new(store, key.into(), state, true)
    }

    /// Loads the state saved for `key`, or returns `None` when there is no
    /// entry.
    ///
    /// Accepts the state JSON that a host saved without a store. This does
    /// not contact the provider.
    pub async fn restore(
        store: Arc<dyn AuthenticationStateStore>,
        key: impl Into<String>,
    ) -> Result<Option<Self>, StoredSessionError> {
        let key = key.into();
        validate_key(&key)?;
        let Some(serialized) = store.load(&key).await.map_err(StoredSessionError::Store)? else {
            return Ok(None);
        };
        // The parser's error is dropped because it can quote the input.
        let state = serde_json::from_str(&serialized)
            .map_err(|_| StoredSessionError::InvalidStoredState)?;
        Self::new(store, key, state, false).map(Some)
    }

    fn new(
        store: Arc<dyn AuthenticationStateStore>,
        key: String,
        state: AuthenticationState,
        unsaved: bool,
    ) -> Result<Self, StoredSessionError> {
        validate_key(&key)?;
        Ok(Self {
            store,
            key,
            operation: tokio::sync::Mutex::new(()),
            state: Mutex::new(SessionState {
                current: Some(Arc::new(state)),
                unsaved,
                deleted: false,
            }),
            signed_out: CancellationHandle::new(),
        })
    }

    /// Returns the current state, or [`StoredSessionError::SignedOut`].
    ///
    /// This does not wait for a running operation. The returned state is a
    /// snapshot that later refreshes do not change.
    pub fn state(&self) -> Result<Arc<AuthenticationState>, StoredSessionError> {
        self.lock_state()
            .current
            .clone()
            .ok_or(StoredSessionError::SignedOut)
    }

    /// Returns whether the session holds state that the store does not have.
    pub fn has_unsaved_changes(&self) -> bool {
        let state = self.lock_state();
        state.current.is_some() && state.unsaved
    }

    /// Saves the current state, without refreshing it.
    ///
    /// Call this after [`Self::create`], and to retry after
    /// [`StoredSessionError::RefreshedButNotSaved`].
    pub async fn save(&self) -> Result<(), StoredSessionError> {
        let _operation = self.operation.lock().await;
        self.write_state().await?.map_err(StoredSessionError::Store)
    }

    /// Refreshes the tokens and saves the new state.
    ///
    /// Concurrent calls run one after another, and each sends its own request
    /// with the refresh token that the previous one left.
    ///
    /// `cancellation` applies until the token response is received. The
    /// provider may have rotated the refresh token by then, so validation and
    /// saving are completed even when the caller cancels. Sign-out also
    /// interrupts the validation. For the same reason, do not drop the
    /// returned future to cancel; use `cancellation`.
    ///
    /// When the refresh itself fails, the state and the store are unchanged.
    /// The refresh token in them may no longer be valid if the failure came
    /// after the token request, because new tokens are dropped when the
    /// returned ID Token cannot be validated.
    /// [`AuthenticationState::refresh_with_additional_parameters`] describes
    /// when this can happen.
    ///
    /// When only saving fails, the result is
    /// [`StoredSessionError::RefreshedButNotSaved`].
    pub async fn refresh(
        &self,
        configuration: &ServiceConfiguration,
        client_id: &str,
        additional_parameters: &BTreeMap<String, String>,
        transport: &dyn HttpTransport,
        cancellation: CancellationHandle,
    ) -> Result<(), StoredSessionError> {
        let _operation = tokio::select! {
            biased;
            _ = self.signed_out.cancelled() => return Err(StoredSessionError::SignedOut),
            _ = cancellation.cancelled() => return Err(AuthError::Cancelled.into()),
            guard = self.operation.lock() => guard,
        };
        let current = self.state()?;

        // The transport receives these handles and can cancel them. Children
        // keep that from marking the session as signed out.
        let request_cancellation = self.signed_out.child();
        let refreshing = current.refreshed(
            configuration,
            client_id,
            additional_parameters,
            transport,
            request_cancellation.clone(),
            self.signed_out.child(),
        );
        tokio::pin!(refreshing);
        let refreshed = tokio::select! {
            biased;
            refreshed = &mut refreshing => refreshed,
            _ = cancellation.cancelled() => {
                // No effect once the token response has been received.
                request_cancellation.cancel();
                refreshing.await
            }
        };
        if self.signed_out.is_cancelled() {
            return Err(StoredSessionError::SignedOut);
        }
        let refreshed = Arc::new(refreshed?);

        {
            let mut state = self.lock_state();
            if state.current.is_none() {
                return Err(StoredSessionError::SignedOut);
            }
            state.current = Some(refreshed);
            // Marked first: if saving fails or is abandoned, the caller can
            // still see that the store has the previous state.
            state.unsaved = true;
        }
        self.write_state()
            .await?
            .map_err(StoredSessionError::RefreshedButNotSaved)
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
    /// provider session, read what those calls need from [`Self::state`]
    /// first.
    pub async fn sign_out(&self) -> Result<(), StoredSessionError> {
        self.lock_state().current = None;
        // Outside the lock, because this can run the waiting tasks' wakers.
        self.signed_out.cancel();

        let _operation = self.operation.lock().await;
        if self.lock_state().deleted {
            return Ok(());
        }
        self.store
            .delete(&self.key)
            .await
            .map_err(StoredSessionError::Store)?;
        self.lock_state().deleted = true;
        Ok(())
    }

    /// Writes the current state to the store. The caller holds `operation`.
    ///
    /// The outer error is [`StoredSessionError::SignedOut`], also when the
    /// sign-out happened during the write; the waiting sign-out then deletes
    /// what was written. The inner error is the store's.
    async fn write_state(&self) -> Result<Result<(), StoreError>, StoredSessionError> {
        let current = self.state()?;
        let written = match serde_json::to_string(&*current) {
            Ok(serialized) => self.store.save(&self.key, &serialized).await,
            // The state has only JSON-compatible members, so this does not
            // happen; report it without the serializer's message.
            Err(_) => Err(StoreError::Other),
        };
        let mut state = self.lock_state();
        if state.current.is_none() {
            return Err(StoredSessionError::SignedOut);
        }
        if written.is_ok() {
            state.unsaved = false;
        }
        Ok(written)
    }

    fn lock_state(&self) -> MutexGuard<'_, SessionState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Prints the status only, never the key or the state.
impl fmt::Debug for StoredSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (signed_out, unsaved) = {
            let state = self.lock_state();
            (state.current.is_none(), state.unsaved)
        };
        f.debug_struct("StoredSession")
            .field("signed_out", &signed_out)
            .field("has_unsaved_changes", &(!signed_out && unsaved))
            .finish_non_exhaustive()
    }
}

fn validate_key(key: &str) -> Result<(), StoredSessionError> {
    if key.is_empty() {
        return Err(AuthError::InvalidInput("store key must not be empty").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
