use std::{fmt, sync::Arc};

use async_trait::async_trait;
use http::{header::HeaderName, HeaderMap, HeaderValue, StatusCode};
use url::Url;

use crate::{
    parameters::are_parameter_names_unique, revoke_token, AuthError, AuthenticationState,
    AuthorizationRequest, AuthorizationResponse, AuthorizationSession, CancellationHandle,
    ClientRegistrationRequest, EndSessionRequest, HttpRequest, HttpResponse, HttpTransport,
    IdTokenClaims, Result, RevocationTokenType, ServiceConfiguration, TokenResponse,
};

mod store;

pub use store::{
    check_state_store_conformance, new_in_memory_state_store, restore_stored_session,
    FfiStoreConformanceError, FfiStoreError, FfiStoredSession, FfiStoredSessionError,
    NativeAuthenticationStateStore,
};

/// Errors exposed to Swift and Kotlin callers.
///
/// The exported `Debug` and `Display` forms leave out the provider
/// description of `AuthorizationServer` and `ClientRegistrationServer`.
#[derive(thiserror::Error, uniffi::Error)]
#[uniffi::export(Debug, Display)]
pub enum FfiError {
    /// A caller-supplied value was invalid: a call argument, saved state,
    /// or configuration.
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// The server response was malformed or failed validation.
    #[error("invalid response: {0}")]
    InvalidResponse(String),
    /// The authorization server rejected the request.
    #[error("authorization server returned error: {code}")]
    AuthorizationServer {
        /// OAuth error code.
        code: String,
        /// Optional human-readable error description.
        description: Option<String>,
    },
    /// The client registration server rejected the request.
    #[error("client registration server returned error: {code}")]
    ClientRegistrationServer {
        /// Registration error code.
        code: String,
        /// Optional human-readable error description.
        description: Option<String>,
    },
    /// An endpoint returned an unexpected status or an unusable OAuth error body.
    #[error("HTTP endpoint returned status {status}")]
    HttpStatus {
        /// HTTP status code.
        status: u16,
    },
    /// The HTTP transport failed and provided a diagnostic message. A
    /// transport error without detail of its own carries the fixed text
    /// "HTTP transport failed".
    #[error("HTTP transport failed: {0}")]
    TransportFailure(String),
    /// The operation was cancelled by the caller or platform.
    #[error("operation was cancelled")]
    Cancelled,
    /// The system clock is earlier than the Unix epoch.
    #[error("system clock is before the Unix epoch")]
    Clock,
    /// Secure random value generation failed.
    #[error("secure random number generation failed")]
    Randomness,
    /// An unexpected internal or serialization error occurred.
    #[error("internal error: {0}")]
    Internal(String),
}

/// Formats a secret string by its length only, never its value.
struct Redacted<'a>(&'a str);

impl fmt::Debug for Redacted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<redacted, {} chars>", self.0.chars().count())
    }
}

fn redacted_option(value: &Option<String>) -> Option<Redacted<'_>> {
    value.as_deref().map(Redacted)
}

/// Formats named values by their names only, never their values.
fn parameter_names<'a, T>(parameters: &'a [T], name: impl Fn(&'a T) -> &'a str) -> Vec<&'a str> {
    parameters.iter().map(name).collect()
}

impl fmt::Debug for FfiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(message) => f.debug_tuple("InvalidInput").field(message).finish(),
            Self::InvalidResponse(message) => {
                f.debug_tuple("InvalidResponse").field(message).finish()
            }
            Self::AuthorizationServer { code, description } => f
                .debug_struct("AuthorizationServer")
                .field("code", code)
                .field("description", &redacted_option(description))
                .finish(),
            Self::ClientRegistrationServer { code, description } => f
                .debug_struct("ClientRegistrationServer")
                .field("code", code)
                .field("description", &redacted_option(description))
                .finish(),
            Self::HttpStatus { status } => f
                .debug_struct("HttpStatus")
                .field("status", status)
                .finish(),
            Self::TransportFailure(message) => {
                f.debug_tuple("TransportFailure").field(message).finish()
            }
            Self::Cancelled => f.write_str("Cancelled"),
            Self::Clock => f.write_str("Clock"),
            Self::Randomness => f.write_str("Randomness"),
            Self::Internal(message) => f.debug_tuple("Internal").field(message).finish(),
        }
    }
}

impl From<AuthError> for FfiError {
    fn from(error: AuthError) -> Self {
        match error {
            AuthError::InvalidInput(message) => Self::InvalidInput(message.to_owned()),
            AuthError::InvalidAuthorizationResponse(message)
            | AuthError::InvalidEndSessionResponse(message)
            | AuthError::InvalidTokenResponse(message)
            | AuthError::InvalidClientRegistrationResponse(message)
            | AuthError::InvalidIdToken(message)
            | AuthError::InvalidJwks(message)
            | AuthError::InvalidDiscoveryMetadata(message) => {
                Self::InvalidResponse(message.to_owned())
            }
            AuthError::AuthorizationServer { code, description } => {
                Self::AuthorizationServer { code, description }
            }
            AuthError::ClientRegistrationServer { code, description } => {
                Self::ClientRegistrationServer { code, description }
            }
            AuthError::Transport => Self::TransportFailure("HTTP transport failed".to_owned()),
            AuthError::TransportFailure(message) => Self::TransportFailure(message),
            AuthError::HttpStatus(status) => Self::HttpStatus {
                status: status.as_u16(),
            },
            AuthError::Cancelled => Self::Cancelled,
            AuthError::Clock => Self::Clock,
            AuthError::Randomness => Self::Randomness,
        }
    }
}

impl From<uniffi::UnexpectedUniFFICallbackError> for FfiError {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::TransportFailure("HTTP transport failed".to_owned())
    }
}

#[derive(uniffi::Object)]
/// Cloneable cancellation signal for native operations and HTTP requests.
pub struct FfiCancellationHandle {
    inner: CancellationHandle,
}

#[uniffi::export]
impl FfiCancellationHandle {
    #[uniffi::constructor]
    /// Creates a cancellation handle that is not cancelled.
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: CancellationHandle::new(),
        })
    }

    /// Cancels the operation; repeated calls have no additional effect.
    pub fn cancel(&self) {
        self.inner.cancel();
    }

    /// Returns whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.inner.is_cancelled()
    }

    /// Suspends until cancellation is requested.
    pub async fn cancelled(&self) {
        self.inner.cancelled().await;
    }
}

#[derive(uniffi::Record)]
/// An HTTP header passed between the core and a native transport.
pub struct FfiHttpHeader {
    /// Header name.
    pub name: String,
    /// Header value as raw bytes.
    pub value: Vec<u8>,
}

#[derive(uniffi::Record)]
/// An HTTP request passed to a native transport.
pub struct FfiHttpRequest {
    /// HTTP method, such as `GET` or `POST`.
    pub method: String,
    /// Absolute endpoint URL.
    pub url: String,
    /// Request headers.
    pub headers: Vec<FfiHttpHeader>,
    /// Request body bytes.
    pub body: Vec<u8>,
}

#[derive(uniffi::Record)]
/// An HTTP response returned by a native transport.
pub struct FfiHttpResponse {
    /// HTTP status code.
    pub status: u16,
    /// Response headers.
    pub headers: Vec<FfiHttpHeader>,
    /// Response body bytes.
    pub body: Vec<u8>,
}

/// Native HTTP transport used by the shared OAuth/OIDC core.
///
/// Implementations must not follow redirects. They must propagate cancellation
/// and return redirect responses to the core without forwarding credentials.
#[uniffi::export(foreign)]
#[async_trait]
pub trait NativeHttpTransport: Send + Sync {
    /// Executes one request and returns its response or transport error.
    async fn execute(
        &self,
        request: FfiHttpRequest,
        cancellation: Arc<FfiCancellationHandle>,
    ) -> std::result::Result<FfiHttpResponse, FfiError>;
}

struct NativeTransport {
    inner: Arc<dyn NativeHttpTransport>,
}

#[async_trait]
impl HttpTransport for NativeTransport {
    async fn execute(
        &self,
        request: HttpRequest,
        cancellation: CancellationHandle,
    ) -> Result<HttpResponse> {
        let response = self
            .inner
            .execute(
                FfiHttpRequest {
                    method: request.method.to_string(),
                    url: request.url.to_string(),
                    headers: headers_to_ffi(request.headers),
                    body: request.body,
                },
                Arc::new(FfiCancellationHandle {
                    inner: cancellation.clone(),
                }),
            )
            .await
            .map_err(|error| match error {
                FfiError::Cancelled => AuthError::Cancelled,
                // Pass the host's diagnostic through as-is. The generated
                // callback boundary maps an error that is not a FfiError to
                // TransportFailure("HTTP transport failed") (see the
                // UnexpectedUniFFICallbackError impl), and rewrapping that in
                // the display text would prefix it again.
                FfiError::TransportFailure(message) => AuthError::TransportFailure(message),
                other => AuthError::TransportFailure(other.to_string()),
            })?;

        let status = StatusCode::from_u16(response.status).map_err(|error| {
            AuthError::TransportFailure(format!("invalid HTTP status: {error}"))
        })?;
        let headers = headers_from_ffi(response.headers)
            .map_err(|error| AuthError::TransportFailure(error.to_string()))?;
        Ok(HttpResponse {
            status,
            headers,
            body: response.body,
        })
    }
}

fn headers_to_ffi(headers: HeaderMap) -> Vec<FfiHttpHeader> {
    headers
        .iter()
        .map(|(name, value)| FfiHttpHeader {
            name: name.to_string(),
            value: value.as_bytes().to_vec(),
        })
        .collect()
}

fn headers_from_ffi(headers: Vec<FfiHttpHeader>) -> std::result::Result<HeaderMap, FfiError> {
    let mut result = HeaderMap::new();
    for header in headers {
        let name = HeaderName::from_bytes(header.name.as_bytes())
            .map_err(|_| FfiError::InvalidResponse("invalid HTTP header name".to_owned()))?;
        let value = HeaderValue::from_bytes(&header.value)
            .map_err(|_| FfiError::InvalidResponse("invalid HTTP header value".to_owned()))?;
        result.append(name, value);
    }
    Ok(result)
}

#[derive(uniffi::Object)]
/// OAuth endpoint configuration shared by native authorization operations.
pub struct FfiServiceConfiguration {
    inner: ServiceConfiguration,
}

#[uniffi::export]
impl FfiServiceConfiguration {
    #[uniffi::constructor]
    /// Creates a configuration from explicit authorization and token endpoints.
    pub fn new(
        authorization_endpoint: String,
        token_endpoint: String,
    ) -> std::result::Result<Arc<Self>, FfiError> {
        let authorization_endpoint = parse_url(&authorization_endpoint, "authorization endpoint")?;
        let token_endpoint = parse_url(&token_endpoint, "token endpoint")?;
        let inner = ServiceConfiguration::new(authorization_endpoint, token_endpoint)?;
        Ok(Arc::new(Self { inner }))
    }

    #[uniffi::constructor]
    /// Discovers and validates OpenID Provider metadata for an issuer.
    pub async fn discover(
        issuer: String,
        transport: Arc<dyn NativeHttpTransport>,
        cancellation: Arc<FfiCancellationHandle>,
    ) -> std::result::Result<Arc<Self>, FfiError> {
        parse_url(&issuer, "issuer")?;
        let transport = NativeTransport { inner: transport };
        let inner =
            ServiceConfiguration::discover(issuer, &transport, cancellation.inner.clone()).await?;
        Ok(Arc::new(Self { inner }))
    }

    /// Configures the issuer and JWKS endpoint used to validate ID Tokens.
    pub fn with_id_token_validation(
        &self,
        issuer: String,
        jwks_uri: String,
    ) -> std::result::Result<Arc<Self>, FfiError> {
        parse_url(&issuer, "issuer")?;
        let jwks_uri = parse_url(&jwks_uri, "JWKS endpoint")?;
        let inner = self
            .inner
            .clone()
            .with_id_token_validation(issuer, jwks_uri)?;
        Ok(Arc::new(Self { inner }))
    }

    /// Adds an HTTPS end-session endpoint.
    pub fn with_end_session_endpoint(
        &self,
        endpoint: String,
    ) -> std::result::Result<Arc<Self>, FfiError> {
        let endpoint = parse_url(&endpoint, "end-session endpoint")?;
        let inner = self.inner.clone().with_end_session_endpoint(endpoint)?;
        Ok(Arc::new(Self { inner }))
    }

    /// Adds an OAuth 2.0 token revocation endpoint: HTTPS, or HTTP on a loopback host.
    pub fn with_revocation_endpoint(
        &self,
        endpoint: String,
    ) -> std::result::Result<Arc<Self>, FfiError> {
        let endpoint = parse_url(&endpoint, "token revocation endpoint")?;
        let inner = self.inner.clone().with_revocation_endpoint(endpoint)?;
        Ok(Arc::new(Self { inner }))
    }

    /// Adds an HTTPS dynamic client registration endpoint.
    pub fn with_registration_endpoint(
        &self,
        endpoint: String,
    ) -> std::result::Result<Arc<Self>, FfiError> {
        let endpoint = parse_url(&endpoint, "registration endpoint")?;
        let inner = self.inner.clone().with_registration_endpoint(endpoint)?;
        Ok(Arc::new(Self { inner }))
    }

    /// Configures the additional audiences the host trusts in ID Tokens.
    ///
    /// The `aud` claim of a validated ID Token must contain the client ID;
    /// every other value must be in this list, or the token is rejected
    /// (OpenID Connect Core 1.0 section 3.1.3.7). The list is empty by
    /// default, which rejects every additional audience. The client ID
    /// itself is always trusted and should not be listed. Calling this
    /// method again replaces the previously configured list.
    pub fn with_trusted_audiences(
        &self,
        audiences: Vec<String>,
    ) -> std::result::Result<Arc<Self>, FfiError> {
        let inner = self.inner.clone().with_trusted_audiences(audiences)?;
        Ok(Arc::new(Self { inner }))
    }

    /// Requires the `iss` parameter in authorization responses (RFC 9207).
    ///
    /// Use this with explicitly configured endpoints when the authorization
    /// server always sends `iss`. A callback without `iss` is then rejected,
    /// and an `iss` that does not exactly equal the configured issuer is
    /// rejected as before: the defense against mix-up attacks when the client
    /// talks to more than one authorization server. The requirement needs an
    /// issuer, configured with `with_id_token_validation` before or after
    /// this call; beginning an authorization without one fails. A discovered
    /// configuration already requires `iss` when its metadata says the server
    /// supports the parameter. The requirement cannot be turned off once set.
    pub fn with_authorization_response_iss_required(&self) -> Arc<Self> {
        let inner = self
            .inner
            .clone()
            .with_authorization_response_iss_required();
        Arc::new(Self { inner })
    }

    /// Returns the authorization endpoint URL.
    pub fn authorization_endpoint(&self) -> String {
        self.inner.authorization_endpoint().to_string()
    }

    /// Returns the token endpoint URL.
    pub fn token_endpoint(&self) -> String {
        self.inner.token_endpoint().to_string()
    }

    /// Returns the configured token revocation endpoint URL, if any.
    pub fn revocation_endpoint(&self) -> Option<String> {
        self.inner.revocation_endpoint().map(ToString::to_string)
    }

    /// Returns the configured issuer identifier, if any, exactly as given.
    pub fn issuer(&self) -> Option<String> {
        self.inner.issuer().map(ToOwned::to_owned)
    }

    /// Returns the configured JWKS URL, if any.
    pub fn jwks_uri(&self) -> Option<String> {
        self.inner.jwks_uri().map(ToString::to_string)
    }

    /// Returns the additional audiences the host trusts in ID Tokens.
    pub fn trusted_audiences(&self) -> Vec<String> {
        self.inner.trusted_audiences().iter().cloned().collect()
    }

    /// Returns whether authorization responses must contain the `iss`
    /// parameter: when the discovery metadata says the server supports it, or
    /// after `with_authorization_response_iss_required`.
    pub fn authorization_response_iss_required(&self) -> bool {
        self.inner.authorization_response_iss_required()
    }
}

/// Requests invalidation of an access token or refresh token under RFC 7009.
///
/// This does not delete local authentication state. The host application must
/// delete state regardless of whether the network operation succeeds.
#[uniffi::export]
pub async fn revoke(
    configuration: Arc<FfiServiceConfiguration>,
    client_id: String,
    token: String,
    token_type_hint: Option<String>,
    transport: Arc<dyn NativeHttpTransport>,
    cancellation: Arc<FfiCancellationHandle>,
) -> std::result::Result<(), FfiError> {
    let token_type_hint = match token_type_hint.as_deref() {
        None => None,
        Some("access_token") => Some(RevocationTokenType::AccessToken),
        Some("refresh_token") => Some(RevocationTokenType::RefreshToken),
        Some(_) => {
            return Err(FfiError::InvalidInput(
                "token type hint must be access_token or refresh_token".to_owned(),
            ));
        }
    };
    let transport = NativeTransport { inner: transport };
    revoke_token(
        &configuration.inner,
        &client_id,
        &token,
        token_type_hint,
        &transport,
        cancellation.inner.clone(),
    )
    .await?;
    Ok(())
}

/// A string-valued OAuth parameter.
#[derive(uniffi::Record)]
pub struct FfiParameter {
    /// Parameter name.
    pub name: String,
    /// Parameter value.
    pub value: String,
}

/// A named JSON value: a token response parameter or an ID Token claim.
#[derive(uniffi::Record)]
pub struct FfiJsonParameter {
    /// Parameter name.
    pub name: String,
    /// Parameter value encoded as JSON text.
    pub value_json: String,
}

/// Inputs for creating an Authorization Code + PKCE request.
#[derive(uniffi::Record)]
pub struct FfiAuthorizationOptions {
    /// Public client identifier.
    pub client_id: String,
    /// Registered callback URI.
    pub redirect_uri: String,
    /// OAuth scopes requested from the authorization server.
    pub scopes: Vec<String>,
    /// Additional authorization request parameters.
    pub additional_parameters: Vec<FfiParameter>,
    /// Additional token exchange parameters.
    pub additional_token_parameters: Vec<FfiParameter>,
    /// Maximum elapsed seconds since the end-user was last authenticated, or
    /// `nil` (Swift) / `null` (Kotlin) to leave the `max_age` authorization
    /// request parameter unset.
    /// When set, the returned ID Token must contain an `auth_time` claim no
    /// older than this value plus the library's clock-skew leeway.
    #[uniffi(default)]
    pub max_age: Option<u64>,
}

#[uniffi::export]
/// Creates a prepared authorization session for a native browser adapter.
pub fn begin_authorization(
    configuration: Arc<FfiServiceConfiguration>,
    options: FfiAuthorizationOptions,
    transport: Arc<dyn NativeHttpTransport>,
) -> std::result::Result<Arc<FfiAuthorizationSession>, FfiError> {
    let redirect_uri = parse_url(&options.redirect_uri, "redirect URI")?;
    let mut request = AuthorizationRequest::new(
        configuration.inner.clone(),
        options.client_id,
        redirect_uri,
        options.scopes,
    )?;
    if let Some(max_age) = options.max_age {
        request = request.with_max_age(max_age);
    }
    request = apply_parameters(request, options.additional_parameters, false)?;
    request = apply_parameters(request, options.additional_token_parameters, true)?;
    let inner = request.begin()?;
    Ok(Arc::new(FfiAuthorizationSession { inner, transport }))
}

fn apply_parameters(
    mut request: AuthorizationRequest,
    parameters: Vec<FfiParameter>,
    token_parameters: bool,
) -> std::result::Result<AuthorizationRequest, FfiError> {
    ensure_unique_parameter_names(&parameters)?;
    for parameter in parameters {
        request = if token_parameters {
            request.with_additional_token_parameter(parameter.name, parameter.value)?
        } else {
            request.with_additional_parameter(parameter.name, parameter.value)?
        };
    }
    Ok(request)
}

fn ensure_unique_parameter_names(parameters: &[FfiParameter]) -> std::result::Result<(), FfiError> {
    if !are_parameter_names_unique(parameters.iter().map(|parameter| parameter.name.as_str())) {
        return Err(FfiError::InvalidInput(
            "parameter names must be unique".to_owned(),
        ));
    }
    Ok(())
}

/// A validated authorization response received from the redirect URI.
#[derive(uniffi::Object)]
pub struct FfiAuthorizationResponse {
    inner: AuthorizationResponse,
}

#[uniffi::export]
impl FfiAuthorizationResponse {
    /// Returns the authorization code.
    pub fn code(&self) -> String {
        self.inner.code().to_owned()
    }

    /// Returns the state matched against the originating session.
    pub fn state(&self) -> String {
        self.inner.state().to_owned()
    }

    /// Returns unrecognized response parameters.
    pub fn additional_parameters(&self) -> Vec<FfiParameter> {
        self.inner
            .additional_parameters()
            .iter()
            .map(|(name, value)| FfiParameter {
                name: name.clone(),
                value: value.clone(),
            })
            .collect()
    }
}

/// Prepared authorization URL and state for parsing a callback and exchanging its code.
#[derive(uniffi::Object)]
pub struct FfiAuthorizationSession {
    inner: AuthorizationSession,
    transport: Arc<dyn NativeHttpTransport>,
}

#[uniffi::export]
impl FfiAuthorizationSession {
    /// Returns the URL to open in an external user agent.
    pub fn authorization_url(&self) -> String {
        self.inner.authorization_url().to_string()
    }

    /// Returns the generated OIDC nonce, if `openid` was requested.
    pub fn nonce(&self) -> Option<String> {
        self.inner.nonce().map(str::to_owned)
    }

    /// Validates a callback URI and extracts its authorization response.
    pub fn parse_redirect(
        &self,
        redirect_uri: String,
    ) -> std::result::Result<Arc<FfiAuthorizationResponse>, FfiError> {
        let redirect_uri = parse_url(&redirect_uri, "authorization redirect")?;
        let inner = self.inner.parse_redirect(&redirect_uri)?;
        Ok(Arc::new(FfiAuthorizationResponse { inner }))
    }

    /// Exchanges the validated code, verifies any ID Token, and returns token state.
    pub async fn exchange_code(
        &self,
        response: Arc<FfiAuthorizationResponse>,
        cancellation: Arc<FfiCancellationHandle>,
    ) -> std::result::Result<Arc<FfiAuthenticationState>, FfiError> {
        let transport = NativeTransport {
            inner: self.transport.clone(),
        };
        let token_response = self
            .inner
            .exchange_code(&transport, &response.inner, cancellation.inner.clone())
            .await?;
        let inner = self.inner.authentication_state(token_response)?;
        Ok(Arc::new(FfiAuthenticationState {
            inner: tokio::sync::Mutex::new(inner),
        }))
    }
}

/// Token values returned by an OAuth token endpoint.
///
/// The exported `Debug` and `Display` forms print each token's length, not
/// its value, and the names of `additional_parameters` without their values.
#[derive(uniffi::Record)]
#[uniffi::export(Debug, Display)]
pub struct FfiTokenResponse {
    /// The access token.
    pub access_token: String,
    /// The token type, typically `Bearer`.
    pub token_type: String,
    /// Access-token lifetime in seconds, if supplied.
    pub expires_in: Option<u64>,
    /// Refresh token, if supplied.
    pub refresh_token: Option<String>,
    /// Granted scopes, if supplied.
    pub scope: Option<String>,
    /// Raw ID Token value, verified before return when present.
    pub id_token: Option<String>,
    /// Unrecognized token response values serialized as JSON text.
    pub additional_parameters: Vec<FfiJsonParameter>,
}

impl fmt::Debug for FfiTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FfiTokenResponse")
            .field("access_token", &Redacted(&self.access_token))
            .field("token_type", &self.token_type)
            .field("expires_in", &self.expires_in)
            .field("refresh_token", &redacted_option(&self.refresh_token))
            .field("scope", &self.scope)
            .field("id_token", &redacted_option(&self.id_token))
            .field(
                "additional_parameters",
                &parameter_names(&self.additional_parameters, |parameter| &parameter.name),
            )
            .finish()
    }
}

impl fmt::Display for FfiTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

impl From<&TokenResponse> for FfiTokenResponse {
    fn from(response: &TokenResponse) -> Self {
        Self {
            access_token: response.access_token.clone(),
            token_type: response.token_type.clone(),
            expires_in: response.expires_in,
            refresh_token: response.refresh_token.clone(),
            scope: response.scope.clone(),
            id_token: response.id_token.clone(),
            additional_parameters: response
                .additional_parameters
                .iter()
                .map(|(name, value)| FfiJsonParameter {
                    name: name.clone(),
                    value_json: value.to_string(),
                })
                .collect(),
        }
    }
}

/// Claims of the ID Token that the library validated, kept in
/// authentication state.
///
/// Identify the end user by `iss` and `sub` together: `sub` is unique only
/// within its issuer. A host that calls the UserInfo endpoint must check that
/// the UserInfo `sub` equals this `sub`.
#[derive(uniffi::Record)]
pub struct FfiIdTokenClaims {
    /// Issuer identifier, compared exactly with the configured issuer.
    pub iss: String,
    /// Subject identifier, unique within `iss`.
    pub sub: String,
    /// Audiences, sorted and de-duplicated.
    pub aud: Vec<String>,
    /// Expiration time of the ID Token as Unix time.
    pub exp: u64,
    /// Time the ID Token was issued as Unix time.
    pub iat: u64,
    /// Time of the end-user authentication as Unix time.
    #[uniffi(default)]
    pub auth_time: Option<u64>,
    /// Authentication Context Class Reference.
    #[uniffi(default)]
    pub acr: Option<String>,
    /// Authentication Methods References.
    #[uniffi(default)]
    pub amr: Option<Vec<String>>,
    /// Authorized party, the client ID when present.
    #[uniffi(default)]
    pub azp: Option<String>,
    /// Every other claim of the ID Token, serialized as JSON text.
    #[uniffi(default)]
    pub additional_claims: Vec<FfiJsonParameter>,
}

impl From<&IdTokenClaims> for FfiIdTokenClaims {
    fn from(claims: &IdTokenClaims) -> Self {
        Self {
            iss: claims.iss.clone(),
            sub: claims.sub.clone(),
            aud: claims.aud.clone(),
            exp: claims.exp,
            iat: claims.iat,
            auth_time: claims.auth_time,
            acr: claims.acr.clone(),
            amr: claims.amr.clone(),
            azp: claims.azp.clone(),
            additional_claims: claims
                .additional_claims
                .iter()
                .map(|(name, value)| FfiJsonParameter {
                    name: name.clone(),
                    value_json: value.to_string(),
                })
                .collect(),
        }
    }
}

/// Serializable token state. The host application is responsible for secure storage.
#[derive(uniffi::Object)]
pub struct FfiAuthenticationState {
    inner: tokio::sync::Mutex<AuthenticationState>,
}

#[uniffi::export]
impl FfiAuthenticationState {
    #[uniffi::constructor]
    /// Restores authentication state from JSON previously produced by [`Self::to_json`].
    pub fn from_json(serialized: String) -> std::result::Result<Arc<Self>, FfiError> {
        let inner = serde_json::from_str(&serialized)
            .map_err(|_| FfiError::InvalidInput("invalid authentication state JSON".to_owned()))?;
        Ok(Arc::new(Self {
            inner: tokio::sync::Mutex::new(inner),
        }))
    }

    /// Serializes this sensitive state for host-managed secure storage.
    pub async fn to_json(&self) -> std::result::Result<String, FfiError> {
        serde_json::to_string(&*self.inner.lock().await)
            .map_err(|error| FfiError::Internal(error.to_string()))
    }

    /// Returns the current token response.
    pub async fn token_response(&self) -> FfiTokenResponse {
        FfiTokenResponse::from(self.inner.lock().await.token_response())
    }

    /// Returns the claims of the validated ID Token, or `None` when the
    /// state has no readable ID Token. Available after code exchange, after
    /// refresh, and after restoring saved state.
    pub async fn id_token_claims(&self) -> Option<FfiIdTokenClaims> {
        self.inner
            .lock()
            .await
            .id_token_claims()
            .map(FfiIdTokenClaims::from)
    }

    /// Returns access-token expiration as Unix time, if known.
    pub async fn expires_at(&self) -> Option<u64> {
        self.inner.lock().await.expires_at()
    }

    /// Returns whether the access token has expired at the supplied Unix time.
    pub async fn is_expired_at(&self, unix_time_seconds: u64) -> Option<bool> {
        self.inner.lock().await.is_expired_at(unix_time_seconds)
    }

    /// Refreshes tokens explicitly and updates state only after a successful response.
    pub async fn refresh(
        &self,
        configuration: Arc<FfiServiceConfiguration>,
        client_id: String,
        additional_parameters: Vec<FfiParameter>,
        transport: Arc<dyn NativeHttpTransport>,
        cancellation: Arc<FfiCancellationHandle>,
    ) -> std::result::Result<(), FfiError> {
        ensure_unique_parameter_names(&additional_parameters)?;
        let additional_parameters = additional_parameters
            .into_iter()
            .map(|parameter| (parameter.name, parameter.value))
            .collect();
        let transport = NativeTransport { inner: transport };
        let mut state = tokio::select! {
            biased;
            _ = cancellation.inner.cancelled() => return Err(FfiError::Cancelled),
            state = self.inner.lock() => state,
        };
        state
            .refresh_with_additional_parameters(
                &configuration.inner,
                &client_id,
                &additional_parameters,
                &transport,
                cancellation.inner.clone(),
            )
            .await?;
        Ok(())
    }
}

/// Inputs for dynamic registration of a native public client.
///
/// The exported `Debug` and `Display` forms print the length of
/// `initial_access_token`, not its value.
#[derive(uniffi::Record)]
#[uniffi::export(Debug, Display)]
pub struct FfiRegistrationOptions {
    /// Registered redirect URIs.
    pub redirect_uris: Vec<String>,
    /// Optional display name sent to the registration endpoint.
    pub client_name: Option<String>,
    /// Optional per-request bearer token for a protected registration endpoint.
    pub initial_access_token: Option<String>,
}

impl fmt::Debug for FfiRegistrationOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FfiRegistrationOptions")
            .field("redirect_uris", &self.redirect_uris)
            .field("client_name", &self.client_name)
            .field(
                "initial_access_token",
                &redacted_option(&self.initial_access_token),
            )
            .finish()
    }
}

impl fmt::Display for FfiRegistrationOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// Public client identifier returned by dynamic registration.
#[derive(uniffi::Record)]
pub struct FfiClientRegistrationResponse {
    /// Registered client ID.
    pub client_id: String,
}

#[uniffi::export]
/// Registers and returns the client ID for a native public client.
pub async fn register_public_client(
    configuration: Arc<FfiServiceConfiguration>,
    options: FfiRegistrationOptions,
    transport: Arc<dyn NativeHttpTransport>,
    cancellation: Arc<FfiCancellationHandle>,
) -> std::result::Result<FfiClientRegistrationResponse, FfiError> {
    let redirect_uris = options
        .redirect_uris
        .iter()
        .map(|uri| parse_url(uri, "redirect URI"))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut request = ClientRegistrationRequest::new(&configuration.inner, redirect_uris)?;
    if let Some(client_name) = options.client_name {
        request = request.with_client_name(client_name)?;
    }
    if let Some(initial_access_token) = options.initial_access_token {
        request = request.with_initial_access_token(initial_access_token)?;
    }
    let transport = NativeTransport { inner: transport };
    let response = request
        .register(&transport, cancellation.inner.clone())
        .await?;
    Ok(FfiClientRegistrationResponse {
        client_id: response.client_id().to_owned(),
    })
}

/// Inputs for an OpenID Connect RP-Initiated Logout request.
///
/// The exported `Debug` and `Display` forms print the length of
/// `id_token_hint` and `logout_hint`, not their values.
#[derive(uniffi::Record)]
#[uniffi::export(Debug, Display)]
pub struct FfiEndSessionOptions {
    /// Public client identifier.
    pub client_id: String,
    /// Optional ID Token hint.
    pub id_token_hint: Option<String>,
    /// Optional callback URI; when set, a random state is validated on return.
    pub post_logout_redirect_uri: Option<String>,
    /// Optional hint about the end-user.
    #[uniffi(default)]
    pub logout_hint: Option<String>,
    /// Optional space-separated list of preferred user-interface locales.
    #[uniffi(default)]
    pub ui_locales: Option<String>,
}

impl fmt::Debug for FfiEndSessionOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FfiEndSessionOptions")
            .field("client_id", &self.client_id)
            .field("id_token_hint", &redacted_option(&self.id_token_hint))
            .field("post_logout_redirect_uri", &self.post_logout_redirect_uri)
            .field("logout_hint", &redacted_option(&self.logout_hint))
            .field("ui_locales", &self.ui_locales)
            .finish()
    }
}

impl fmt::Display for FfiEndSessionOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// A validated end-session callback.
#[derive(uniffi::Record)]
pub struct FfiEndSessionResponse {
    /// Validated state value.
    pub state: String,
    /// Unrecognized response parameters.
    pub additional_parameters: Vec<FfiParameter>,
}

/// Logout URL and state used to validate an optional post-logout callback.
#[derive(uniffi::Object)]
pub struct FfiEndSessionSession {
    inner: crate::EndSessionSession,
}

#[uniffi::export]
impl FfiEndSessionSession {
    /// Returns the URL to open in an external user agent.
    pub fn end_session_url(&self) -> String {
        self.inner.end_session_url().to_string()
    }

    /// Validates the post-logout callback URI and returns its response.
    pub fn parse_redirect(
        &self,
        redirect_uri: String,
    ) -> std::result::Result<FfiEndSessionResponse, FfiError> {
        let redirect_uri = parse_url(&redirect_uri, "end-session redirect")?;
        let response = self.inner.parse_redirect(&redirect_uri)?;
        Ok(FfiEndSessionResponse {
            state: response.state().to_owned(),
            additional_parameters: response
                .additional_parameters()
                .iter()
                .map(|(name, value)| FfiParameter {
                    name: name.clone(),
                    value: value.clone(),
                })
                .collect(),
        })
    }
}

#[uniffi::export]
/// Creates a logout session for a configured end-session endpoint.
pub fn begin_end_session(
    configuration: Arc<FfiServiceConfiguration>,
    options: FfiEndSessionOptions,
) -> std::result::Result<Arc<FfiEndSessionSession>, FfiError> {
    let mut request = EndSessionRequest::new(&configuration.inner, options.client_id)?;
    if let Some(id_token_hint) = options.id_token_hint {
        request = request.with_id_token_hint(id_token_hint)?;
    }
    if let Some(logout_hint) = options.logout_hint {
        request = request.with_logout_hint(logout_hint)?;
    }
    if let Some(ui_locales) = options.ui_locales {
        request = request.with_ui_locales(ui_locales)?;
    }
    if let Some(redirect_uri) = options.post_logout_redirect_uri {
        request = request
            .with_post_logout_redirect_uri(parse_url(&redirect_uri, "post-logout redirect URI")?)?;
    }
    Ok(Arc::new(FfiEndSessionSession {
        inner: request.begin()?,
    }))
}

fn parse_url(value: &str, description: &str) -> std::result::Result<Url, FfiError> {
    Url::parse(value)
        .map_err(|_| FfiError::InvalidInput(format!("{description} is not a valid URL")))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use http::Method;

    use super::*;

    struct RecordingTransport {
        request: Mutex<Option<FfiHttpRequest>>,
        response: std::result::Result<FfiHttpResponse, FfiError>,
    }

    #[async_trait]
    impl NativeHttpTransport for RecordingTransport {
        async fn execute(
            &self,
            request: FfiHttpRequest,
            _cancellation: Arc<FfiCancellationHandle>,
        ) -> std::result::Result<FfiHttpResponse, FfiError> {
            *self.request.lock().unwrap() = Some(request);
            match &self.response {
                Ok(response) => Ok(FfiHttpResponse {
                    status: response.status,
                    headers: response
                        .headers
                        .iter()
                        .map(|header| FfiHttpHeader {
                            name: header.name.clone(),
                            value: header.value.clone(),
                        })
                        .collect(),
                    body: response.body.clone(),
                }),
                Err(FfiError::Cancelled) => Err(FfiError::Cancelled),
                Err(_) => Err(FfiError::TransportFailure(
                    "HTTP transport failed".to_owned(),
                )),
            }
        }
    }

    fn authorization_options() -> FfiAuthorizationOptions {
        FfiAuthorizationOptions {
            client_id: "native-client".into(),
            redirect_uri: "com.example.app:/callback".into(),
            scopes: vec![],
            additional_parameters: vec![],
            additional_token_parameters: vec![],
            max_age: None,
        }
    }

    #[test]
    fn native_authorization_rejects_reserved_and_duplicate_additional_parameters() {
        let configuration = FfiServiceConfiguration::new(
            "https://issuer.example/authorize".into(),
            "https://issuer.example/token".into(),
        )
        .unwrap();
        let transport = Arc::new(RecordingTransport {
            request: Mutex::new(None),
            response: Err(FfiError::TransportFailure(
                "HTTP transport failed".to_owned(),
            )),
        });
        for (token, names) in [
            (
                false,
                vec![
                    "",
                    "client_id",
                    "code_challenge",
                    "code_challenge_method",
                    "max_age",
                    "nonce",
                    "redirect_uri",
                    "response_type",
                    "scope",
                    "state",
                ],
            ),
            (
                true,
                vec![
                    "",
                    "client_assertion",
                    "client_assertion_type",
                    "client_id",
                    "client_secret",
                    "code",
                    "code_verifier",
                    "grant_type",
                    "redirect_uri",
                    "refresh_token",
                    "scope",
                ],
            ),
        ] {
            for name in names {
                let mut options = authorization_options();
                let parameters = if token {
                    &mut options.additional_token_parameters
                } else {
                    &mut options.additional_parameters
                };
                parameters.push(FfiParameter {
                    name: name.into(),
                    value: "override".into(),
                });
                assert!(
                    matches!(
                        begin_authorization(configuration.clone(), options, transport.clone()),
                        Err(FfiError::InvalidInput(_))
                    ),
                    "accepted {name}, token={token}"
                );
            }
            let mut options = authorization_options();
            let parameters = if token {
                &mut options.additional_token_parameters
            } else {
                &mut options.additional_parameters
            };
            for value in ["first", "second"] {
                parameters.push(FfiParameter {
                    name: "audience".into(),
                    value: value.into(),
                });
            }
            assert!(matches!(
                begin_authorization(configuration.clone(), options, transport.clone()),
                Err(FfiError::InvalidInput(_))
            ));
        }
        assert!(transport.request.lock().unwrap().is_none());
    }

    #[test]
    fn native_callback_uses_core_encoding_and_session_validation() {
        let configuration = FfiServiceConfiguration::new(
            "https://issuer.example/authorize".into(),
            "https://issuer.example/token".into(),
        )
        .unwrap();
        let transport = Arc::new(RecordingTransport {
            request: Mutex::new(None),
            response: Err(FfiError::TransportFailure(
                "HTTP transport failed".to_owned(),
            )),
        });
        let session =
            begin_authorization(configuration, authorization_options(), transport.clone()).unwrap();
        let url = Url::parse(&session.authorization_url()).unwrap();
        let state = url
            .query_pairs()
            .find(|(name, _)| name == "state")
            .unwrap()
            .1
            .into_owned();
        for query in [
            format!("code=%FF&state={state}"),
            format!("code=value&state={state}&%73tate={state}"),
            "code=value&state=another-operation".into(),
        ] {
            assert!(matches!(
                session.parse_redirect(format!("com.example.app:/callback?{query}")),
                Err(FfiError::InvalidResponse(_))
            ));
        }
        let response = session
            .parse_redirect(format!(
                "com.example.app:/callback?code=a%2Bb&state={state}"
            ))
            .unwrap();
        assert_eq!(response.code(), "a+b");
        assert!(transport.request.lock().unwrap().is_none());
    }

    #[test]
    fn native_callback_error_text_is_limited_to_the_rfc_6749_character_set() {
        let configuration = FfiServiceConfiguration::new(
            "https://issuer.example/authorize".into(),
            "https://issuer.example/token".into(),
        )
        .unwrap();
        let transport = Arc::new(RecordingTransport {
            request: Mutex::new(None),
            response: Err(FfiError::TransportFailure(
                "HTTP transport failed".to_owned(),
            )),
        });
        let session =
            begin_authorization(configuration, authorization_options(), transport.clone()).unwrap();
        let url = Url::parse(&session.authorization_url()).unwrap();
        let state = url
            .query_pairs()
            .find(|(name, _)| name == "state")
            .unwrap()
            .1
            .into_owned();
        let invalid_values = [
            "a\nb",     // newline
            "a\u{1b}b", // ESC
            "aéb",      // non-ASCII
            "a\"b",     // quote
            "a\\b",     // backslash
        ];
        // `error_uri` additionally rejects spaces, which the character set
        // allows but a URI cannot contain.
        let uri_invalid_values = ["a\nb", "a\u{1b}b", "aéb", "a\"b", "a\\b", "uri with spaces"];
        let valid_values = ["access_denied", "Denied", "https://issuer.example/help"];
        // One invalid character class at a time, in one field at a time,
        // with the other error fields valid, so each rejection depends on
        // the field under test.
        for (field_index, field) in ["error", "error_description", "error_uri"]
            .into_iter()
            .enumerate()
        {
            let values: &[&str] = if field == "error_uri" {
                &uri_invalid_values
            } else {
                &invalid_values
            };
            for value in values {
                let mut case = [
                    ("error", valid_values[0]),
                    ("error_description", valid_values[1]),
                    ("error_uri", valid_values[2]),
                ];
                case[field_index] = (field, value);
                let mut serializer = url::form_urlencoded::Serializer::new(String::new());
                for (name, value) in &case {
                    serializer.append_pair(name, value);
                }
                serializer.append_pair("state", &state);
                let query = serializer.finish();
                assert!(
                    matches!(
                        session.parse_redirect(format!("com.example.app:/callback?{query}")),
                        Err(FfiError::InvalidResponse(_))
                    ),
                    "{field}={value:?} must be rejected"
                );
            }
        }
        // Valid printable-ASCII error text is still surfaced as an
        // authorization server error; the error_uri is validated, not
        // returned.
        assert!(matches!(
            session.parse_redirect(format!(
                "com.example.app:/callback?error=access_denied&error_description=Denied&error_uri=https%3A%2F%2Fissuer.example%2Fhelp&state={state}"
            )),
            Err(FfiError::AuthorizationServer { code, .. }) if code == "access_denied"
        ));
        assert!(transport.request.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn native_registration_error_text_is_limited_to_the_rfc_6749_character_set() {
        let configuration = FfiServiceConfiguration::new(
            "https://issuer.example/authorize".into(),
            "https://issuer.example/token".into(),
        )
        .unwrap()
        .with_registration_endpoint("https://issuer.example/register".into())
        .unwrap();
        let register = |body: &str| {
            let transport = Arc::new(RecordingTransport {
                request: Mutex::new(None),
                response: Ok(FfiHttpResponse {
                    status: 400,
                    headers: vec![],
                    body: body.as_bytes().to_vec(),
                }),
            });
            let options = FfiRegistrationOptions {
                redirect_uris: vec!["com.example.app:/callback".into()],
                client_name: None,
                initial_access_token: None,
            };
            register_public_client(
                configuration.clone(),
                options,
                transport,
                FfiCancellationHandle::new(),
            )
        };
        // JSON source fragments, one invalid character class each.
        let invalid_values = [
            r#"a\nb"#,     // newline
            r#"a\u001bb"#, // ESC
            "aéb",         // non-ASCII
            r#"a\"b"#,     // quote
            r#"a\\b"#,     // backslash
        ];
        // `error_uri` additionally rejects spaces, which the character set
        // allows but a URI cannot contain. These are JSON source fragments
        // too, so that each body decodes and the shared parser rejects it.
        let uri_invalid_values = [
            "uri with spaces", // space
            r#"a\nb"#,         // newline
            r#"a\u001bb"#,     // ESC
            "aéb",             // non-ASCII
            r#"a\"b"#,         // quote
            r#"a\\b"#,         // backslash
        ];
        // One invalid character class at a time, in one field at a time,
        // with the other fields valid, so each rejection depends on the
        // field under test.
        for (field_index, field) in ["error", "error_description", "error_uri"]
            .into_iter()
            .enumerate()
        {
            let values: &[&str] = if field == "error_uri" {
                &uri_invalid_values
            } else {
                &invalid_values
            };
            for value in values {
                let mut case = [
                    ("error", "access_denied"),
                    ("error_description", "Denied"),
                    ("error_uri", "https://issuer.example/help"),
                ];
                case[field_index] = (field, value);
                let body = format!(
                    "{{\"{}\":\"{}\",\"{}\":\"{}\",\"{}\":\"{}\"}}",
                    case[0].0, case[0].1, case[1].0, case[1].1, case[2].0, case[2].1
                );
                let result = register(&body).await;
                assert!(
                    matches!(result, Err(FfiError::HttpStatus { status }) if status == 400),
                    "{field}={value} must be rejected"
                );
            }
        }
        // Like the token and callback surfaces, a body is unusable when its
        // code is absent, empty, or of the wrong JSON type, or when
        // `error_description` or `error_uri` is present but not a string.
        for body in [
            "{}",
            r#"{"error":null}"#,
            r#"{"error":""}"#,
            r#"{"error":1}"#,
            r#"{"error":{}}"#,
            r#"{"error":"access_denied","error_description":null}"#,
            r#"{"error":"access_denied","error_description":1}"#,
            r#"{"error":"access_denied","error_description":{}}"#,
            r#"{"error":"access_denied","error_uri":null}"#,
            r#"{"error":"access_denied","error_uri":1}"#,
            r#"{"error":"access_denied","error_uri":{}}"#,
        ] {
            let result = register(body).await;
            assert!(
                matches!(result, Err(FfiError::HttpStatus { status }) if status == 400),
                "accepted {body}"
            );
        }
        // Valid printable-ASCII error text is still surfaced as a client
        // registration server error.
        let result = register(
            r#"{"error":"invalid_redirect_uri","error_description":"redirect URI is not allowed"}"#,
        )
        .await;
        assert!(matches!(
            result,
            Err(FfiError::ClientRegistrationServer { code, description: Some(description) })
                if code == "invalid_redirect_uri" && description == "redirect URI is not allowed"
        ));
    }

    #[tokio::test]
    async fn native_revocation_preserves_status_and_oauth_error_classification() {
        let configuration = FfiServiceConfiguration::new(
            "https://issuer.example/authorize".into(),
            "https://issuer.example/token".into(),
        )
        .unwrap()
        .with_revocation_endpoint("https://issuer.example/revoke".into())
        .unwrap();
        for (status, body) in [
            (200, "not JSON"),
            (204, ""),
            (400, r#"{"error":"unsupported_token_type"}"#),
            (400, r#"{"error":"one","error":"two"}"#),
            (503, r#"{"error":"temporarily_unavailable"}"#),
        ] {
            let transport = Arc::new(RecordingTransport {
                request: Mutex::new(None),
                response: Ok(FfiHttpResponse {
                    status,
                    headers: vec![],
                    body: body.as_bytes().to_vec(),
                }),
            });
            let result = revoke(
                configuration.clone(),
                "client".into(),
                "token".into(),
                Some("refresh_token".into()),
                transport.clone(),
                FfiCancellationHandle::new(),
            )
            .await;
            match status {
                200 => result.unwrap(),
                400 if body.contains("unsupported_token_type") => assert!(
                    matches!(result, Err(FfiError::AuthorizationServer { code, .. }) if code == "unsupported_token_type")
                ),
                _ => assert!(
                    matches!(result, Err(FfiError::HttpStatus { status: actual }) if actual == status)
                ),
            }
            assert!(transport.request.lock().unwrap().is_some());
        }
    }

    #[tokio::test]
    async fn native_revocation_rejects_unknown_hint_and_precancelled_requests() {
        let configuration = FfiServiceConfiguration::new(
            "https://issuer.example/authorize".into(),
            "https://issuer.example/token".into(),
        )
        .unwrap()
        .with_revocation_endpoint("https://issuer.example/revoke".into())
        .unwrap();
        let transport = Arc::new(RecordingTransport {
            request: Mutex::new(None),
            response: Err(FfiError::TransportFailure(
                "HTTP transport failed".to_owned(),
            )),
        });
        assert!(matches!(
            revoke(
                configuration.clone(),
                "client".into(),
                "token".into(),
                Some("unknown_hint".into()),
                transport.clone(),
                FfiCancellationHandle::new()
            )
            .await,
            Err(FfiError::InvalidInput(_))
        ));
        let cancellation = FfiCancellationHandle::new();
        cancellation.cancel();
        assert!(matches!(
            revoke(
                configuration,
                "client".into(),
                "token".into(),
                None,
                transport.clone(),
                cancellation
            )
            .await,
            Err(FfiError::Cancelled)
        ));
        assert!(transport.request.lock().unwrap().is_none());
    }

    fn refresh_state() -> Arc<FfiAuthenticationState> {
        FfiAuthenticationState::from_json(r#"{"token_response":{"access_token":"old","token_type":"Bearer","refresh_token":"refresh"}}"#.into()).unwrap()
    }

    struct QueuedTransport {
        bodies: Mutex<std::collections::VecDeque<Vec<u8>>>,
    }

    #[async_trait]
    impl NativeHttpTransport for QueuedTransport {
        async fn execute(
            &self,
            _request: FfiHttpRequest,
            _cancellation: Arc<FfiCancellationHandle>,
        ) -> std::result::Result<FfiHttpResponse, FfiError> {
            let body = self.bodies.lock().unwrap().pop_front().unwrap();
            Ok(FfiHttpResponse {
                status: 200,
                headers: vec![],
                body,
            })
        }
    }

    #[test]
    fn service_configuration_holds_trusted_audiences() {
        let configuration = FfiServiceConfiguration::new(
            "https://issuer.example/authorize".into(),
            "https://issuer.example/token".into(),
        )
        .unwrap();
        assert!(configuration.trusted_audiences().is_empty());

        let configuration = configuration
            .with_trusted_audiences(vec![
                "https://trusted.example".to_owned(),
                "native-client".to_owned(),
            ])
            .unwrap();
        assert_eq!(
            configuration.trusted_audiences(),
            vec![
                "https://trusted.example".to_owned(),
                "native-client".to_owned()
            ]
        );

        assert!(matches!(
            configuration.with_trusted_audiences(vec!["".into()]),
            Err(FfiError::InvalidInput(_))
        ));
    }

    #[test]
    fn service_configuration_can_require_the_authorization_response_iss() {
        let configuration = FfiServiceConfiguration::new(
            "https://issuer.example/authorize".into(),
            "https://issuer.example/token".into(),
        )
        .unwrap();
        assert!(!configuration.authorization_response_iss_required());

        let required = configuration.with_authorization_response_iss_required();
        assert!(required.authorization_response_iss_required());
        // The original configuration is unchanged.
        assert!(!configuration.authorization_response_iss_required());

        let required = required
            .with_id_token_validation(
                "https://issuer.example/".into(),
                "https://issuer.example/keys".into(),
            )
            .unwrap();
        assert!(required.authorization_response_iss_required());
    }

    #[tokio::test]
    async fn native_refresh_rejects_an_id_token_for_another_subject_without_mutating_state() {
        use crate::id_token::tests::{jwks, TestKey};

        let key = TestKey::rs256();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let id_token = |subject: &str| {
            key.sign(serde_json::json!({
                "iss": "https://issuer.example/",
                "sub": subject,
                "aud": "native-client",
                "exp": now + 300,
                "iat": now,
            }))
        };
        // State JSON saved before the claims were recorded: the baseline comes
        // from the stored ID Token.
        let state = FfiAuthenticationState::from_json(
            serde_json::json!({
                "token_response": {
                    "access_token": "old",
                    "token_type": "Bearer",
                    "refresh_token": "refresh",
                    "id_token": id_token("user-123"),
                }
            })
            .to_string(),
        )
        .unwrap();
        let before = state.to_json().await.unwrap();
        let saved: serde_json::Value = serde_json::from_str(&before).unwrap();
        assert_eq!(saved["id_token_claims"]["sub"], "user-123");

        let configuration = FfiServiceConfiguration::new(
            "https://issuer.example/authorize".into(),
            "https://issuer.example/token".into(),
        )
        .unwrap()
        .with_id_token_validation(
            "https://issuer.example/".into(),
            "https://issuer.example/keys".into(),
        )
        .unwrap();
        let transport = Arc::new(QueuedTransport {
            bodies: Mutex::new(
                [
                    serde_json::json!({
                        "access_token": "new",
                        "token_type": "Bearer",
                        "id_token": id_token("someone-else"),
                    }),
                    jwks(&[&key]),
                ]
                .iter()
                .map(|body| serde_json::to_vec(body).unwrap())
                .collect(),
            ),
        });
        assert!(matches!(
            state
                .refresh(
                    configuration,
                    "native-client".into(),
                    vec![],
                    transport,
                    FfiCancellationHandle::new()
                )
                .await,
            Err(FfiError::InvalidResponse(message))
                if message == "refreshed ID Token subject does not match the original"
        ));
        assert_eq!(state.to_json().await.unwrap(), before);
    }

    #[tokio::test]
    async fn native_refresh_rejects_reserved_and_duplicate_parameters_without_mutating_state() {
        let configuration = FfiServiceConfiguration::new(
            "https://issuer.example/authorize".into(),
            "https://issuer.example/token".into(),
        )
        .unwrap();
        let transport = Arc::new(RecordingTransport {
            request: Mutex::new(None),
            response: Err(FfiError::TransportFailure(
                "HTTP transport failed".to_owned(),
            )),
        });
        let state = refresh_state();
        let before = state.to_json().await.unwrap();
        for name in [
            "",
            "client_assertion",
            "client_assertion_type",
            "client_id",
            "client_secret",
            "code",
            "code_verifier",
            "grant_type",
            "redirect_uri",
            "refresh_token",
            "scope",
        ] {
            assert!(matches!(
                state
                    .refresh(
                        configuration.clone(),
                        "client".into(),
                        vec![FfiParameter {
                            name: name.into(),
                            value: "override".into()
                        }],
                        transport.clone(),
                        FfiCancellationHandle::new()
                    )
                    .await,
                Err(FfiError::InvalidInput(_))
            ));
        }
        let duplicates = ["first", "second"]
            .into_iter()
            .map(|value| FfiParameter {
                name: "audience".into(),
                value: value.into(),
            })
            .collect();
        assert!(matches!(
            state
                .refresh(
                    configuration,
                    "client".into(),
                    duplicates,
                    transport.clone(),
                    FfiCancellationHandle::new()
                )
                .await,
            Err(FfiError::InvalidInput(_))
        ));
        assert!(transport.request.lock().unwrap().is_none());
        assert_eq!(state.to_json().await.unwrap(), before);
    }

    #[tokio::test]
    async fn native_refresh_preserves_allowed_extension_and_omitted_refresh_token() {
        let configuration = FfiServiceConfiguration::new(
            "https://issuer.example/authorize".into(),
            "https://issuer.example/token".into(),
        )
        .unwrap();
        let transport = Arc::new(RecordingTransport {
            request: Mutex::new(None),
            response: Ok(FfiHttpResponse {
                status: 200,
                headers: vec![],
                body: br#"{"access_token":"new","token_type":"Bearer"}"#.to_vec(),
            }),
        });
        let state = refresh_state();
        state
            .refresh(
                configuration,
                "client".into(),
                vec![FfiParameter {
                    name: "audience".into(),
                    value: "resource+/=&".into(),
                }],
                transport.clone(),
                FfiCancellationHandle::new(),
            )
            .await
            .unwrap();
        let request = transport.request.lock().unwrap().take().unwrap();
        let form: std::collections::BTreeMap<_, _> = url::form_urlencoded::parse(&request.body)
            .into_owned()
            .collect();
        assert_eq!(form["audience"], "resource+/=&");
        assert_eq!(form["grant_type"], "refresh_token");
        assert_eq!(form["refresh_token"], "refresh");
        let response = state.token_response().await;
        assert_eq!(response.access_token, "new");
        assert_eq!(response.refresh_token.as_deref(), Some("refresh"));
    }

    #[tokio::test]
    async fn native_refresh_cancellation_does_not_wait_for_another_state_operation() {
        let configuration = FfiServiceConfiguration::new(
            "https://issuer.example/authorize".into(),
            "https://issuer.example/token".into(),
        )
        .unwrap();
        let transport = Arc::new(RecordingTransport {
            request: Mutex::new(None),
            response: Err(FfiError::TransportFailure(
                "HTTP transport failed".to_owned(),
            )),
        });
        let state = refresh_state();
        let before = state.to_json().await.unwrap();
        let held = state.inner.lock().await;
        let cancellation = FfiCancellationHandle::new();
        let waiting = state.refresh(
            configuration,
            "client".into(),
            vec![],
            transport.clone(),
            cancellation.clone(),
        );
        tokio::pin!(waiting);
        std::future::poll_fn(|cx| {
            assert!(std::future::Future::poll(waiting.as_mut(), cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        cancellation.cancel();
        assert!(matches!(
            tokio::time::timeout(std::time::Duration::from_secs(2), waiting)
                .await
                .unwrap(),
            Err(FfiError::Cancelled)
        ));
        drop(held);
        assert_eq!(state.to_json().await.unwrap(), before);
        assert!(transport.request.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn issuer_identifier_is_kept_exactly() {
        for issuer in [
            "https://idp.example",
            "https://idp.example/",
            "https://idp.example/tenant",
        ] {
            let configuration = FfiServiceConfiguration::new(
                "https://idp.example/authorize".into(),
                "https://idp.example/token".into(),
            )
            .unwrap()
            .with_id_token_validation(issuer.into(), "https://idp.example/keys".into())
            .unwrap();
            assert_eq!(configuration.issuer().as_deref(), Some(issuer));

            for (metadata_issuer, accepted) in [
                (issuer.to_owned(), true),
                (
                    issuer
                        .strip_suffix('/')
                        .map_or_else(|| format!("{issuer}/"), ToOwned::to_owned),
                    false,
                ),
            ] {
                let transport = Arc::new(RecordingTransport {
                    request: Mutex::new(None),
                    response: Ok(FfiHttpResponse {
                        status: 200,
                        headers: vec![],
                        body: serde_json::to_vec(&serde_json::json!({
                            "issuer": metadata_issuer,
                            "authorization_endpoint": "https://idp.example/authorize",
                            "token_endpoint": "https://idp.example/token",
                        }))
                        .unwrap(),
                    }),
                });
                let result = FfiServiceConfiguration::discover(
                    issuer.into(),
                    transport.clone(),
                    FfiCancellationHandle::new(),
                )
                .await;
                let expected_url = if issuer.contains("/tenant") {
                    "https://idp.example/tenant/.well-known/openid-configuration"
                } else {
                    "https://idp.example/.well-known/openid-configuration"
                };
                assert_eq!(
                    transport.request.lock().unwrap().as_ref().unwrap().url,
                    expected_url
                );
                if accepted {
                    assert_eq!(result.unwrap().issuer().as_deref(), Some(issuer));
                } else {
                    assert!(result.is_err(), "{issuer} accepted {metadata_issuer}");
                }
            }
        }
    }

    #[tokio::test]
    async fn exact_issuer_identifier_is_used_for_code_exchange_and_refresh() {
        use crate::id_token::tests::{jwks, TestKey};

        const ISSUER: &str = "https://idp.example";
        let key = TestKey::rs256();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let id_token = |iss: &str, nonce: Option<&str>| {
            let mut claims = serde_json::json!({
                "iss": iss,
                "sub": "user-123",
                "aud": "native-client",
                "exp": now + 300,
                "iat": now,
            });
            if let Some(nonce) = nonce {
                claims["nonce"] = nonce.into();
            }
            key.sign(claims)
        };
        let token_response = |id_token: String| {
            serde_json::json!({
                "access_token": "access",
                "token_type": "Bearer",
                "refresh_token": "refresh",
                "id_token": id_token,
            })
        };
        let transport = |bodies: Vec<serde_json::Value>| {
            Arc::new(QueuedTransport {
                bodies: Mutex::new(
                    bodies
                        .iter()
                        .map(|body| serde_json::to_vec(body).unwrap())
                        .collect(),
                ),
            })
        };
        let configuration = FfiServiceConfiguration::new(
            "https://idp.example/authorize".into(),
            "https://idp.example/token".into(),
        )
        .unwrap()
        .with_id_token_validation(ISSUER.into(), "https://idp.example/keys".into())
        .unwrap();

        let mut accepted_state = None;
        for (iss, accepted) in [(ISSUER, true), ("https://idp.example/", false)] {
            let mut options = authorization_options();
            options.scopes = vec!["openid".into()];
            let session_transport = transport(vec![]);
            let session =
                begin_authorization(configuration.clone(), options, session_transport.clone())
                    .unwrap();
            // The ID Token carries the nonce, which is only known once the
            // session exists.
            let nonce = session.nonce().unwrap();
            session_transport.bodies.lock().unwrap().extend(
                [token_response(id_token(iss, Some(&nonce))), jwks(&[&key])]
                    .iter()
                    .map(|body| serde_json::to_vec(body).unwrap()),
            );
            let url = Url::parse(&session.authorization_url()).unwrap();
            let state = url
                .query_pairs()
                .find(|(name, _)| name == "state")
                .unwrap()
                .1
                .into_owned();
            let response = session
                .parse_redirect(format!("com.example.app:/callback?code=code&state={state}"))
                .unwrap();
            let result = session
                .exchange_code(response, FfiCancellationHandle::new())
                .await;
            if accepted {
                accepted_state = Some(result.unwrap());
            } else {
                assert!(
                    matches!(
                        result,
                        Err(FfiError::InvalidResponse(message))
                            if message == "signature or required claims are invalid"
                    ),
                    "code exchange accepted iss {iss} for issuer {ISSUER}"
                );
            }
        }

        let state = accepted_state.unwrap();
        for (iss, accepted) in [(ISSUER, true), ("https://idp.example/", false)] {
            let before = state.to_json().await.unwrap();
            let result = state
                .refresh(
                    configuration.clone(),
                    "native-client".into(),
                    vec![],
                    transport(vec![token_response(id_token(iss, None)), jwks(&[&key])]),
                    FfiCancellationHandle::new(),
                )
                .await;
            if accepted {
                result.unwrap();
            } else {
                assert!(
                    matches!(
                        result,
                        Err(FfiError::InvalidResponse(message))
                            if message == "signature or required claims are invalid"
                    ),
                    "refresh accepted iss {iss} for issuer {ISSUER}"
                );
                assert_eq!(state.to_json().await.unwrap(), before);
            }
        }
    }

    #[tokio::test]
    async fn native_authorization_sends_max_age_and_checks_auth_time_on_code_exchange() {
        use crate::id_token::tests::{jwks, TestKey};

        const ISSUER: &str = "https://idp.example";
        let key = TestKey::rs256();
        let configuration = FfiServiceConfiguration::new(
            "https://idp.example/authorize".into(),
            "https://idp.example/token".into(),
        )
        .unwrap()
        .with_id_token_validation(ISSUER.into(), "https://idp.example/keys".into())
        .unwrap();

        // Exchanges a code for an ID Token with the given auth_time, through
        // a session begun from options with the given max_age. The auth_time
        // values stay far from the window's edge, because the check reads the
        // real clock.
        let exchange = |max_age: Option<u64>, auth_time: Option<u64>| {
            let configuration = configuration.clone();
            let key = &key;
            async move {
                let mut options = authorization_options();
                options.scopes = vec!["openid".into()];
                options.max_age = max_age;
                let transport = Arc::new(QueuedTransport {
                    bodies: Mutex::new(Default::default()),
                });
                let session =
                    begin_authorization(configuration, options, transport.clone()).unwrap();
                let url = Url::parse(&session.authorization_url()).unwrap();
                let sent_max_age = url
                    .query_pairs()
                    .find(|(name, _)| name == "max_age")
                    .map(|(_, value)| value.into_owned());
                assert_eq!(sent_max_age, max_age.map(|max_age| max_age.to_string()));
                let state = url
                    .query_pairs()
                    .find(|(name, _)| name == "state")
                    .unwrap()
                    .1
                    .into_owned();

                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs();
                let mut claims = serde_json::json!({
                    "iss": ISSUER,
                    "sub": "user-123",
                    "aud": "native-client",
                    "exp": now + 300,
                    "iat": now,
                    "nonce": session.nonce().unwrap(),
                });
                if let Some(auth_time) = auth_time {
                    claims["auth_time"] = auth_time.into();
                }
                transport.bodies.lock().unwrap().extend(
                    [
                        serde_json::json!({
                            "access_token": "access",
                            "token_type": "Bearer",
                            "id_token": key.sign(claims),
                        }),
                        jwks(&[key]),
                    ]
                    .iter()
                    .map(|body| serde_json::to_vec(body).unwrap()),
                );
                let response = session
                    .parse_redirect(format!("com.example.app:/callback?code=code&state={state}"))
                    .unwrap();
                session
                    .exchange_code(response, FfiCancellationHandle::new())
                    .await
            }
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let rejected = |result: std::result::Result<Arc<FfiAuthenticationState>, FfiError>,
                        expected: &str| matches!(result, Err(FfiError::InvalidResponse(message)) if message == expected);

        // Leaving max_age unset sends no parameter and skips the check.
        exchange(None, None).await.unwrap();
        // A fresh auth_time is accepted.
        exchange(Some(300), Some(now)).await.unwrap();
        // A missing or stale auth_time is rejected.
        assert!(rejected(
            exchange(Some(300), None).await,
            "ID Token is missing the auth_time claim"
        ));
        assert!(rejected(
            exchange(Some(300), Some(now - 1_000)).await,
            "ID Token's auth_time is too old"
        ));
    }

    #[tokio::test]
    async fn id_token_claims_follow_code_exchange_refresh_and_restore() {
        use crate::id_token::tests::{jwks, TestKey};

        const ISSUER: &str = "https://idp.example/";
        let key = TestKey::rs256();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let token_response = |claims: serde_json::Value| {
            serde_json::json!({
                "access_token": "access",
                "token_type": "Bearer",
                "refresh_token": "refresh",
                "id_token": key.sign(claims),
            })
        };
        let transport = |bodies: Vec<serde_json::Value>| {
            Arc::new(QueuedTransport {
                bodies: Mutex::new(
                    bodies
                        .iter()
                        .map(|body| serde_json::to_vec(body).unwrap())
                        .collect(),
                ),
            })
        };
        let configuration = FfiServiceConfiguration::new(
            "https://idp.example/authorize".into(),
            "https://idp.example/token".into(),
        )
        .unwrap()
        .with_id_token_validation(ISSUER.into(), "https://idp.example/keys".into())
        .unwrap();

        let mut options = authorization_options();
        options.scopes = vec!["openid".into()];
        let session_transport = transport(vec![]);
        let session =
            begin_authorization(configuration.clone(), options, session_transport.clone()).unwrap();
        let nonce = session.nonce().unwrap();
        session_transport.bodies.lock().unwrap().extend(
            [
                token_response(serde_json::json!({
                    "iss": ISSUER,
                    "sub": "user-123",
                    "aud": "native-client",
                    "exp": now + 300,
                    "iat": now,
                    "auth_time": now - 10,
                    "acr": "urn:example:loa:2",
                    "amr": ["pwd"],
                    "nonce": nonce,
                    "email": "user@example.com",
                })),
                jwks(&[&key]),
            ]
            .iter()
            .map(|body| serde_json::to_vec(body).unwrap()),
        );
        let url = Url::parse(&session.authorization_url()).unwrap();
        let state = url
            .query_pairs()
            .find(|(name, _)| name == "state")
            .unwrap()
            .1
            .into_owned();
        let response = session
            .parse_redirect(format!("com.example.app:/callback?code=code&state={state}"))
            .unwrap();
        let state = session
            .exchange_code(response, FfiCancellationHandle::new())
            .await
            .unwrap();

        let claims = state.id_token_claims().await.unwrap();
        assert_eq!(claims.iss, ISSUER);
        assert_eq!(claims.sub, "user-123");
        assert_eq!(claims.aud, ["native-client"]);
        assert_eq!((claims.exp, claims.iat), (now + 300, now));
        assert_eq!(claims.auth_time, Some(now - 10));
        assert_eq!(claims.acr.as_deref(), Some("urn:example:loa:2"));
        assert_eq!(claims.amr, Some(vec!["pwd".to_owned()]));
        assert_eq!(claims.azp, None);
        let additional: Vec<_> = claims
            .additional_claims
            .iter()
            .map(|claim| (claim.name.as_str(), claim.value_json.clone()))
            .collect();
        assert_eq!(
            additional,
            [
                ("email", "\"user@example.com\"".to_owned()),
                ("nonce", serde_json::to_string(&nonce).unwrap()),
            ]
        );

        state
            .refresh(
                configuration.clone(),
                "native-client".into(),
                vec![],
                transport(vec![
                    token_response(serde_json::json!({
                        "iss": ISSUER,
                        "sub": "user-123",
                        "aud": "native-client",
                        "exp": now + 600,
                        "iat": now + 1,
                    })),
                    jwks(&[&key]),
                ]),
                FfiCancellationHandle::new(),
            )
            .await
            .unwrap();
        let claims = state.id_token_claims().await.unwrap();
        assert_eq!((claims.exp, claims.iat), (now + 600, now + 1));
        assert_eq!(claims.auth_time, Some(now - 10));
        assert_eq!(claims.acr.as_deref(), Some("urn:example:loa:2"));
        assert!(claims.additional_claims.is_empty());

        let restored = FfiAuthenticationState::from_json(state.to_json().await.unwrap()).unwrap();
        let restored_claims = restored.id_token_claims().await.unwrap();
        assert_eq!(restored_claims.sub, "user-123");
        assert_eq!(restored_claims.exp, now + 600);

        // State saved before the claims were recorded reads them from its
        // stored ID Token.
        let legacy = serde_json::json!({
            "token_response": {
                "access_token": "access",
                "token_type": "Bearer",
                "id_token": key.sign(serde_json::json!({
                    "iss": ISSUER,
                    "sub": "legacy-user",
                    "aud": "native-client",
                    "exp": 2_000,
                    "iat": 1_000,
                })),
            },
            "expires_at": null,
        });
        let legacy = FfiAuthenticationState::from_json(legacy.to_string()).unwrap();
        let legacy_claims = legacy.id_token_claims().await.unwrap();
        assert_eq!(
            (legacy_claims.iss.as_str(), legacy_claims.sub.as_str()),
            (ISSUER, "legacy-user")
        );
        assert_eq!((legacy_claims.exp, legacy_claims.iat), (2_000, 1_000));

        let without_id_token = FfiAuthenticationState::from_json(
            r#"{"token_response":{"access_token":"a","token_type":"Bearer"},"expires_at":null}"#
                .into(),
        )
        .unwrap();
        assert!(without_id_token.id_token_claims().await.is_none());
    }

    #[tokio::test]
    async fn native_transport_preserves_http_data_and_cancellation() {
        let recording = Arc::new(RecordingTransport {
            request: Mutex::new(None),
            response: Ok(FfiHttpResponse {
                status: 201,
                headers: vec![FfiHttpHeader {
                    name: "x-response".to_owned(),
                    value: b"ok".to_vec(),
                }],
                body: b"response".to_vec(),
            }),
        });
        let transport = NativeTransport {
            inner: recording.clone(),
        };
        let mut headers = HeaderMap::new();
        headers.insert("x-request", HeaderValue::from_static("value"));
        let response = transport
            .execute(
                HttpRequest {
                    method: Method::POST,
                    url: Url::parse("https://issuer.example/token").unwrap(),
                    headers,
                    body: b"request".to_vec(),
                },
                CancellationHandle::new(),
            )
            .await
            .unwrap();

        let request = recording.request.lock().unwrap().take().unwrap();
        assert_eq!(request.method, "POST");
        assert_eq!(request.url, "https://issuer.example/token");
        assert_eq!(request.headers[0].name, "x-request");
        assert_eq!(request.headers[0].value, b"value");
        assert_eq!(request.body, b"request");
        assert_eq!(response.status, StatusCode::CREATED);
        assert_eq!(response.headers["x-response"], "ok");
        assert_eq!(response.body, b"response");

        let cancelled = NativeTransport {
            inner: Arc::new(RecordingTransport {
                request: Mutex::new(None),
                response: Err(FfiError::Cancelled),
            }),
        };
        assert!(matches!(
            cancelled
                .execute(
                    HttpRequest {
                        method: Method::GET,
                        url: Url::parse("https://issuer.example/keys").unwrap(),
                        headers: HeaderMap::new(),
                        body: Vec::new(),
                    },
                    CancellationHandle::new(),
                )
                .await,
            Err(AuthError::Cancelled)
        ));
    }

    fn assert_redacted(text: &str, secrets: &[&str], expected: &[&str]) {
        // The failure message names the secret by its index only, so a
        // failing test does not print the value it found.
        for (index, secret) in secrets.iter().enumerate() {
            assert!(
                !text.contains(secret),
                "string form contains secret number {index}"
            );
        }
        for part in expected {
            assert!(text.contains(part), "{text:?} does not contain {part:?}");
        }
    }

    #[test]
    fn token_response_string_forms_redact_tokens() {
        let response = FfiTokenResponse {
            access_token: "secret-access".into(),
            token_type: "Bearer".into(),
            expires_in: Some(3600),
            refresh_token: Some("secret-refresh".into()),
            scope: Some("openid profile".into()),
            id_token: Some("secret.id.token".into()),
            additional_parameters: vec![FfiJsonParameter {
                name: "extra".into(),
                value_json: "\"secret-extra\"".into(),
            }],
        };
        let secrets = [
            "secret-access",
            "secret-refresh",
            "secret.id.token",
            "secret-extra",
        ];
        let expected = [
            "access_token: <redacted, 13 chars>",
            "refresh_token: Some(<redacted, 14 chars>)",
            "id_token: Some(<redacted, 15 chars>)",
            "token_type: \"Bearer\"",
            "expires_in: Some(3600)",
            "scope: Some(\"openid profile\")",
            "additional_parameters: [\"extra\"]",
        ];
        assert_redacted(&format!("{response:?}"), &secrets, &expected);
        assert_eq!(response.to_string(), format!("{response:?}"));

        let response = FfiTokenResponse {
            refresh_token: None,
            id_token: None,
            ..response
        };
        assert_redacted(
            &response.to_string(),
            &secrets,
            &["refresh_token: None", "id_token: None"],
        );
    }

    #[test]
    fn end_session_options_string_forms_redact_id_token_hint_and_logout_hint() {
        let options = FfiEndSessionOptions {
            client_id: "native-client".into(),
            id_token_hint: Some("secret.id.token".into()),
            post_logout_redirect_uri: Some("com.example.app:/logout".into()),
            logout_hint: Some("user@example.com".into()),
            ui_locales: Some("en-US".into()),
        };
        let expected = [
            "client_id: \"native-client\"",
            "id_token_hint: Some(<redacted, 15 chars>)",
            "post_logout_redirect_uri: Some(\"com.example.app:/logout\")",
            "logout_hint: Some(<redacted, 16 chars>)",
            "ui_locales: Some(\"en-US\")",
        ];
        assert_redacted(
            &format!("{options:?}"),
            &["secret.id.token", "user@example.com"],
            &expected,
        );
        assert_eq!(options.to_string(), format!("{options:?}"));
    }

    #[test]
    fn begin_end_session_forwards_logout_hint_and_ui_locales_to_the_url() {
        let configuration = FfiServiceConfiguration::new(
            "https://issuer.example/authorize".into(),
            "https://issuer.example/token".into(),
        )
        .unwrap()
        .with_end_session_endpoint("https://issuer.example/logout".into())
        .unwrap();
        let session = begin_end_session(
            configuration,
            FfiEndSessionOptions {
                client_id: "native-client".into(),
                id_token_hint: None,
                post_logout_redirect_uri: None,
                logout_hint: Some("user@example.com".into()),
                ui_locales: Some("en-US de-DE".into()),
            },
        )
        .unwrap();
        let url = Url::parse(&session.end_session_url()).unwrap();
        // Decode the query values: substring matching would accept
        // logout_hint=user@example.com.org or ui_locales=en-US.
        assert_eq!(
            url.query_pairs()
                .find(|(name, _)| name == "logout_hint")
                .map(|(_, value)| value.into_owned()),
            Some("user@example.com".to_owned())
        );
        assert_eq!(
            url.query_pairs()
                .find(|(name, _)| name == "ui_locales")
                .map(|(_, value)| value.into_owned()),
            Some("en-US de-DE".to_owned())
        );
    }

    #[test]
    fn registration_options_string_forms_redact_initial_access_token() {
        let options = FfiRegistrationOptions {
            redirect_uris: vec!["com.example.app:/callback".into()],
            client_name: Some("Example".into()),
            initial_access_token: Some("secret-initial".into()),
        };
        let expected = [
            "redirect_uris: [\"com.example.app:/callback\"]",
            "client_name: Some(\"Example\")",
            "initial_access_token: Some(<redacted, 14 chars>)",
        ];
        assert_redacted(&format!("{options:?}"), &["secret-initial"], &expected);
        assert_eq!(options.to_string(), format!("{options:?}"));
    }

    #[test]
    fn error_string_forms_redact_provider_description() {
        let errors = [
            FfiError::AuthorizationServer {
                code: "invalid_grant".into(),
                description: Some("secret provider text".into()),
            },
            FfiError::ClientRegistrationServer {
                code: "invalid_redirect_uri".into(),
                description: Some("secret provider text".into()),
            },
        ];
        for error in errors {
            let debug = format!("{error:?}");
            assert_redacted(
                &debug,
                &["secret provider text"],
                &["description: Some(<redacted, 20 chars>)"],
            );
            assert_redacted(&error.to_string(), &["secret provider text"], &[]);
        }
        assert_eq!(
            format!(
                "{:?}",
                FfiError::AuthorizationServer {
                    code: "invalid_grant".into(),
                    description: None,
                }
            ),
            "AuthorizationServer { code: \"invalid_grant\", description: None }"
        );
        assert_eq!(
            format!("{:?}", FfiError::TransportFailure("offline".into())),
            "TransportFailure(\"offline\")"
        );
        assert_eq!(
            format!("{:?}", FfiError::HttpStatus { status: 503 }),
            "HttpStatus { status: 503 }"
        );
        assert_eq!(format!("{:?}", FfiError::Cancelled), "Cancelled");
    }
}
