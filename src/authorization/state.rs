use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{value::RawValue, Value};

use super::{
    http::{send_token_request, serialize_token_form},
    json::{take_optional_string, take_optional_u64, take_required_string, UniqueJsonObject},
    validation::validate_additional_token_parameters,
    ServiceConfiguration,
};
use crate::{
    id_token::{preload_jwks, validate_id_token_if_present, IdTokenClaims},
    AuthError, CancellationHandle, HttpTransport, Result,
};

#[derive(Clone, Serialize, Deserialize)]
/// Token values returned by an OAuth token endpoint.
pub struct TokenResponse {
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
    /// Raw ID Token value. Tokens returned by code exchange are verified before return.
    pub id_token: Option<String>,
    #[serde(default)]
    /// Unrecognized token response values preserved as JSON.
    pub additional_parameters: BTreeMap<String, Value>,
}

/// Serializable token state. The host application remains responsible for secure storage.
///
/// The state keeps the claims of its validated ID Token
/// ([`IdTokenClaims`], read with [`Self::id_token_claims`]) so that refresh
/// can reject a returned ID Token for a different identity. State saved
/// without these claims takes them from its stored ID Token when it is
/// deserialized. State saved with claims in an earlier form keeps their
/// identity and `auth_time`, and takes the other claims from its stored ID
/// Token.
#[derive(Clone, Serialize, Deserialize)]
#[serde(from = "SerializedAuthenticationState")]
pub struct AuthenticationState {
    token_response: TokenResponse,
    expires_at: Option<u64>,
    #[serde(default)]
    oidc_nonce: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id_token_claims: Option<IdTokenClaims>,
}

/// The serialized form of [`AuthenticationState`], including state saved by
/// versions that did not record the ID Token claims.
#[derive(Deserialize)]
struct SerializedAuthenticationState {
    token_response: TokenResponse,
    expires_at: Option<u64>,
    #[serde(default)]
    oidc_nonce: Option<String>,
    /// Kept as raw JSON and read on its own, so that claims in the earlier
    /// form can be migrated, and claims that this version cannot read, in
    /// another form or nested too deeply for serde_json to read as a
    /// [`Value`], fall back to the stored ID Token instead of failing.
    #[serde(default)]
    id_token_claims: Option<Box<RawValue>>,
}

impl From<SerializedAuthenticationState> for AuthenticationState {
    fn from(serialized: SerializedAuthenticationState) -> Self {
        let saved = serialized
            .id_token_claims
            .and_then(|saved| serde_json::from_str(saved.get()).ok());
        let id_token_claims = restored_id_token_claims(saved, &serialized.token_response);
        Self {
            token_response: serialized.token_response,
            expires_at: serialized.expires_at,
            oidc_nonce: serialized.oidc_nonce,
            id_token_claims,
        }
    }
}

/// The identity record saved by the first version that recorded ID Token
/// claims, before `exp`, `iat`, `acr`, `amr`, and the additional claims were
/// added.
#[derive(Deserialize)]
struct EarlierIdTokenClaims {
    iss: String,
    sub: String,
    aud: Vec<String>,
    #[serde(default)]
    azp: Option<String>,
    #[serde(default)]
    auth_time: Option<u64>,
}

/// Returns the claims of restored state.
///
/// Claims saved in the current form are used as they are. Claims saved in
/// the earlier form keep their identity and `auth_time` baseline, which may
/// come from an ID Token that a later refresh replaced, and take the other
/// claims from the stored ID Token. State saved before the claims were
/// recorded, or with claims that cannot be read as JSON, takes them from its
/// stored ID Token, which this library validated when it was returned.
/// Without a readable stored ID Token, the
/// next ID Token validated on refresh becomes the baseline.
fn restored_id_token_claims(
    saved: Option<Value>,
    token_response: &TokenResponse,
) -> Option<IdTokenClaims> {
    let Some(saved) = saved else {
        return stored_id_token_claims(token_response);
    };
    if let Ok(claims) = IdTokenClaims::deserialize(&saved) {
        return Some(claims);
    }
    let stored = stored_id_token_claims(token_response);
    // Only a record with no member outside the earlier form is migrated. A
    // current-form record that cannot be read (for example with an
    // unreadable `amr`) takes its claims from the stored ID Token.
    let earlier = if is_earlier_id_token_claims(&saved) {
        EarlierIdTokenClaims::deserialize(&saved).ok()
    } else {
        None
    };
    match (earlier, stored) {
        (Some(earlier), Some(stored)) => Some(IdTokenClaims {
            iss: earlier.iss,
            sub: earlier.sub,
            aud: earlier.aud,
            azp: earlier.azp,
            auth_time: earlier.auth_time,
            ..stored
        }),
        (_, stored) => stored,
    }
}

/// Whether a saved claims record is an object with only the members of
/// [`EarlierIdTokenClaims`].
fn is_earlier_id_token_claims(saved: &Value) -> bool {
    const EARLIER_MEMBERS: [&str; 5] = ["iss", "sub", "aud", "azp", "auth_time"];
    saved.as_object().is_some_and(|members| {
        members
            .keys()
            .all(|member| EARLIER_MEMBERS.contains(&member.as_str()))
    })
}

fn stored_id_token_claims(token_response: &TokenResponse) -> Option<IdTokenClaims> {
    token_response
        .id_token
        .as_deref()
        .and_then(IdTokenClaims::read_stored)
}

/// Checks a refreshed ID Token against the original one (OIDC Core 12.2) and
/// returns the claims to keep.
///
/// `iss`, `sub`, and `aud` must be the same. A present `auth_time` must equal
/// the original one; a refreshed ID Token without `auth_time` keeps the
/// original value. `azp` is checked against the client ID during validation
/// and need not be present in both tokens. `azp`, `acr`, and `amr` keep the
/// original values when the refreshed ID Token omits them; `exp`, `iat`, and
/// the additional claims come from the refreshed ID Token.
fn merge_refreshed_id_token_claims(
    original: &IdTokenClaims,
    refreshed: IdTokenClaims,
) -> Result<IdTokenClaims> {
    if refreshed.iss != original.iss {
        return Err(AuthError::InvalidIdToken(
            "refreshed ID Token issuer does not match the original",
        ));
    }
    if refreshed.sub != original.sub {
        return Err(AuthError::InvalidIdToken(
            "refreshed ID Token subject does not match the original",
        ));
    }
    if refreshed.aud != original.aud {
        return Err(AuthError::InvalidIdToken(
            "refreshed ID Token audience does not match the original",
        ));
    }
    if let (Some(original_auth_time), Some(refreshed_auth_time)) =
        (original.auth_time, refreshed.auth_time)
    {
        if original_auth_time != refreshed_auth_time {
            return Err(AuthError::InvalidIdToken(
                "refreshed ID Token auth_time does not match the original",
            ));
        }
    }
    Ok(IdTokenClaims {
        auth_time: original.auth_time.or(refreshed.auth_time),
        acr: refreshed.acr.or_else(|| original.acr.clone()),
        amr: refreshed.amr.or_else(|| original.amr.clone()),
        azp: refreshed.azp.or_else(|| original.azp.clone()),
        ..refreshed
    })
}

impl AuthenticationState {
    /// Creates state and records expiry relative to the current system time.
    ///
    /// Use [`AuthorizationSession::authentication_state`] when the state
    /// follows an OIDC authorization and must retain that request's nonce.
    ///
    /// [`AuthorizationSession::authentication_state`]: super::AuthorizationSession::authentication_state
    pub fn new(token_response: TokenResponse) -> Result<Self> {
        Self::new_with_oidc_nonce(token_response, None)
    }

    /// Creates state while retaining the nonce used for the OIDC authorization.
    ///
    /// This state contains sensitive tokens. The host application must encrypt
    /// it before persisting it.
    pub fn new_with_oidc_nonce(
        token_response: TokenResponse,
        oidc_nonce: Option<String>,
    ) -> Result<Self> {
        if oidc_nonce
            .as_deref()
            .is_some_and(|nonce| nonce.trim().is_empty())
        {
            return Err(AuthError::InvalidInput("OIDC nonce must not be empty"));
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| AuthError::Clock)?;
        Self::new_at_with_oidc_nonce(token_response, now.as_secs(), oidc_nonce)
    }

    #[cfg(test)]
    pub(super) fn new_at(token_response: TokenResponse, now: u64) -> Result<Self> {
        Self::new_at_with_oidc_nonce(token_response, now, None)
    }

    fn new_at_with_oidc_nonce(
        token_response: TokenResponse,
        now: u64,
        oidc_nonce: Option<String>,
    ) -> Result<Self> {
        let expires_at = token_response
            .expires_in
            .map(|expires_in| {
                now.checked_add(expires_in)
                    .ok_or(AuthError::InvalidTokenResponse(
                        "expires_in exceeds the supported range",
                    ))
            })
            .transpose()?;
        let id_token_claims = stored_id_token_claims(&token_response);
        Ok(Self {
            token_response,
            expires_at,
            oidc_nonce,
            id_token_claims,
        })
    }

    /// Returns the current token response.
    pub fn token_response(&self) -> &TokenResponse {
        &self.token_response
    }

    /// Returns the claims of the ID Token that this library validated on code
    /// exchange or refresh, or `None` when the state has no readable ID Token.
    ///
    /// Bind accounts to `iss` and `sub` together. State created with
    /// [`Self::new`] from a token response that did not come from
    /// [`AuthorizationSession::exchange_code`] or a refresh reports the claims
    /// of whatever ID Token that response contains, without validating it.
    ///
    /// [`AuthorizationSession::exchange_code`]: super::AuthorizationSession::exchange_code
    pub fn id_token_claims(&self) -> Option<&IdTokenClaims> {
        self.id_token_claims.as_ref()
    }

    /// Returns the access-token expiration as seconds since the Unix epoch.
    pub fn expires_at(&self) -> Option<u64> {
        self.expires_at
    }

    /// Returns `None` when the token response did not include `expires_in`.
    pub fn is_expired_at(&self, unix_time_seconds: u64) -> Option<bool> {
        self.expires_at
            .map(|expires_at| unix_time_seconds >= expires_at)
    }

    /// Refreshes explicitly and only updates this state after a successful response.
    ///
    /// No automatic refresh is performed. If the operation fails, the existing
    /// state remains unchanged, but its refresh token may no longer be valid:
    /// see [`Self::refresh_with_additional_parameters`].
    pub async fn refresh(
        &mut self,
        configuration: &ServiceConfiguration,
        client_id: &str,
        transport: &dyn HttpTransport,
        cancellation: CancellationHandle,
    ) -> Result<()> {
        self.refresh_with_additional_parameters(
            configuration,
            client_id,
            &BTreeMap::new(),
            transport,
            cancellation,
        )
        .await
    }

    /// Refreshes using additional token endpoint parameters.
    ///
    /// A returned ID Token is validated and must have the same `iss`, `sub`,
    /// and `aud` as the original one, and the same `auth_time` when it
    /// contains one.
    ///
    /// No automatic refresh is performed. If the operation fails, the existing
    /// state remains unchanged.
    ///
    /// When this state has an ID Token and `configuration` has an issuer and a
    /// JWKS endpoint, the signing keys are loaded before the token request. If
    /// that fails, the refresh token has not been sent, and a retry is safe.
    ///
    /// A failure or cancellation after the refresh token was sent can still
    /// lose a rotated one: the response may not arrive, and the new tokens are
    /// dropped when the returned ID Token cannot be validated. That is the
    /// case when the ID Token is invalid, when `configuration` has no issuer
    /// or JWKS endpoint, or when a JWKS request fails after the token request.
    /// Such a request is made only if this state has no ID Token, or if the
    /// new one is signed with a key that the loaded keys do not include.
    pub async fn refresh_with_additional_parameters(
        &mut self,
        configuration: &ServiceConfiguration,
        client_id: &str,
        additional_parameters: &BTreeMap<String, String>,
        transport: &dyn HttpTransport,
        cancellation: CancellationHandle,
    ) -> Result<()> {
        *self = self
            .refreshed(
                configuration,
                client_id,
                additional_parameters,
                transport,
                cancellation.clone(),
                cancellation,
            )
            .await?;
        Ok(())
    }

    /// Requests new tokens and returns the resulting state, leaving this one
    /// unchanged.
    ///
    /// `request_cancellation` applies until the token response is received,
    /// including to the JWKS request made before the token request.
    /// From then on the provider may have rotated the refresh token, so the
    /// ID Token validation has its own `validation_cancellation`.
    pub(crate) async fn refreshed(
        &self,
        configuration: &ServiceConfiguration,
        client_id: &str,
        additional_parameters: &BTreeMap<String, String>,
        transport: &dyn HttpTransport,
        request_cancellation: CancellationHandle,
        validation_cancellation: CancellationHandle,
    ) -> Result<Self> {
        if client_id.trim().is_empty() {
            return Err(AuthError::InvalidInput("client ID must not be empty"));
        }
        validate_additional_token_parameters(additional_parameters)?;
        let refresh_token = self
            .token_response
            .refresh_token
            .as_deref()
            .filter(|refresh_token| !refresh_token.trim().is_empty())
            .ok_or(AuthError::InvalidInput(
                "authentication state has no refresh token",
            ))?;

        // The provider may rotate the refresh token when it answers, and a
        // failed validation drops the new one. When an ID Token is likely to
        // be returned, find a JWKS failure before the refresh token is sent.
        let preloaded_jwks = match (&configuration.issuer, &configuration.jwks_uri) {
            (Some(_), Some(jwks_uri)) if self.token_response.id_token.is_some() => Some(
                preload_jwks(
                    jwks_uri,
                    &configuration.jwks_cache,
                    transport,
                    request_cancellation.clone(),
                )
                .await?,
            ),
            _ => None,
        };

        let body = serialize_token_form(
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
                ("client_id", client_id),
            ],
            additional_parameters,
        );
        let mut refreshed = send_token_request(
            &configuration.token_endpoint,
            body,
            transport,
            request_cancellation,
        )
        .await?;
        let refreshed_claims = validate_id_token_if_present(
            refreshed.id_token.as_deref(),
            configuration.issuer.as_deref(),
            configuration.jwks_uri.as_ref(),
            client_id,
            self.oidc_nonce.as_deref(),
            false,
            &configuration.trusted_audiences,
            preloaded_jwks.as_deref(),
            &configuration.jwks_cache,
            transport,
            validation_cancellation,
        )
        .await?;
        let id_token_claims = match refreshed_claims {
            Some(claims) => Some(match &self.id_token_claims {
                Some(original) => merge_refreshed_id_token_claims(original, claims)?,
                None => claims,
            }),
            None => self.id_token_claims.clone(),
        };

        if refreshed.refresh_token.is_none() {
            refreshed.refresh_token = Some(refresh_token.to_owned());
        }
        if refreshed.scope.is_none() {
            refreshed.scope = self.token_response.scope.clone();
        }
        if refreshed.id_token.is_none() {
            refreshed.id_token = self.token_response.id_token.clone();
        }

        let mut updated_state = Self::new(refreshed)?;
        updated_state.oidc_nonce = self.oidc_nonce.clone();
        updated_state.id_token_claims = id_token_claims;
        Ok(updated_state)
    }
}

pub(super) fn parse_token_response(body: &[u8]) -> Result<TokenResponse> {
    let UniqueJsonObject(mut object) = serde_json::from_slice(body).map_err(|_| {
        AuthError::InvalidTokenResponse("response is not a JSON object with unique member names")
    })?;
    if object.contains_key("error") {
        return Err(AuthError::InvalidTokenResponse(
            "successful token response contains an error",
        ));
    }

    let access_token = take_required_string(&mut object, "access_token")?;
    let token_type = take_required_string(&mut object, "token_type")?;
    if access_token.is_empty() || token_type.is_empty() {
        return Err(AuthError::InvalidTokenResponse(
            "access_token and token_type must not be empty",
        ));
    }

    let expires_in = take_optional_u64(&mut object, "expires_in")?;
    let refresh_token = take_optional_string(&mut object, "refresh_token")?;
    if matches!(refresh_token.as_deref(), Some("")) {
        return Err(AuthError::InvalidTokenResponse(
            "refresh_token must not be empty",
        ));
    }
    let scope = take_optional_string(&mut object, "scope")?;
    let id_token = take_optional_string(&mut object, "id_token")?;

    Ok(TokenResponse {
        access_token,
        token_type,
        expires_in,
        refresh_token,
        scope,
        id_token,
        additional_parameters: object.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, sync::Mutex};

    use async_trait::async_trait;
    use http::{Method, StatusCode};
    use url::{form_urlencoded, Url};

    use super::*;
    use crate::{
        authorization::{test_support::*, validation::RESERVED_TOKEN_PARAMETERS},
        id_token::{
            tests::{jwks, TestKey},
            MAX_ADDITIONAL_CLAIM_DEPTH,
        },
        HttpRequest, HttpResponse,
    };

    fn unix_now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    fn oidc_configuration(issuer: &str) -> ServiceConfiguration {
        service_configuration()
            .with_id_token_validation(
                Url::parse(issuer).unwrap(),
                Url::parse("https://issuer.example/keys").unwrap(),
            )
            .unwrap()
    }

    fn id_token_claims(subject: &str, auth_time: Option<u64>) -> Value {
        let now = unix_now();
        let mut claims = serde_json::json!({
            "iss": "https://issuer.example/",
            "sub": subject,
            "aud": "native-client",
            "exp": now + 300,
            "iat": now,
        });
        if let Some(auth_time) = auth_time {
            claims["auth_time"] = serde_json::json!(auth_time);
        }
        claims
    }

    fn oidc_state(id_token: Option<String>) -> AuthenticationState {
        AuthenticationState::new(TokenResponse {
            access_token: "old-access".to_owned(),
            token_type: "Bearer".to_owned(),
            expires_in: None,
            refresh_token: Some("old-refresh".to_owned()),
            scope: Some("openid".to_owned()),
            id_token,
            additional_parameters: BTreeMap::new(),
        })
        .unwrap()
    }

    fn ok_response(body: Value) -> Result<HttpResponse> {
        Ok(HttpResponse {
            status: StatusCode::OK,
            headers: http::HeaderMap::new(),
            body: serde_json::to_vec(&body).unwrap(),
        })
    }

    /// Answers token requests (POST) and JWKS requests (GET) from separate
    /// queues, and records the order in which they arrive.
    struct RefreshProvider {
        token_responses: Mutex<VecDeque<Result<HttpResponse>>>,
        jwks_responses: Mutex<VecDeque<Result<HttpResponse>>>,
        methods: Mutex<Vec<Method>>,
    }

    impl RefreshProvider {
        fn new(
            token_responses: Vec<Result<HttpResponse>>,
            jwks_responses: Vec<Result<HttpResponse>>,
        ) -> Self {
            Self {
                token_responses: Mutex::new(token_responses.into()),
                jwks_responses: Mutex::new(jwks_responses.into()),
                methods: Mutex::new(Vec::new()),
            }
        }

        fn methods(&self) -> Vec<Method> {
            self.methods.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl HttpTransport for RefreshProvider {
        async fn execute(
            &self,
            request: HttpRequest,
            _cancellation: CancellationHandle,
        ) -> Result<HttpResponse> {
            let responses = if request.method == Method::GET {
                &self.jwks_responses
            } else {
                &self.token_responses
            };
            self.methods.lock().unwrap().push(request.method);
            let response = responses.lock().unwrap().pop_front();
            response.expect("unexpected request")
        }
    }

    /// A token response that rotates the refresh token.
    fn rotated_response(id_token: Option<&str>) -> Result<HttpResponse> {
        let mut body = serde_json::json!({
            "access_token": "new-access",
            "token_type": "Bearer",
            "refresh_token": "new-refresh",
        });
        if let Some(id_token) = id_token {
            body["id_token"] = serde_json::json!(id_token);
        }
        ok_response(body)
    }

    fn jwks_response(keys: &[&TestKey], cache_control: &'static str) -> Result<HttpResponse> {
        let mut response = ok_response(jwks(keys))?;
        response.headers.insert(
            http::header::CACHE_CONTROL,
            http::HeaderValue::from_static(cache_control),
        );
        Ok(response)
    }

    fn refresh_token(state: &AuthenticationState) -> Option<&str> {
        state.token_response().refresh_token.as_deref()
    }

    fn refresh_transport(id_token: Option<&str>, key: &TestKey) -> RefreshProvider {
        let mut token_response = serde_json::json!({
            "access_token": "new-access",
            "token_type": "Bearer",
        });
        if let Some(id_token) = id_token {
            token_response["id_token"] = serde_json::json!(id_token);
        }
        RefreshProvider::new(
            vec![ok_response(token_response)],
            vec![ok_response(jwks(&[key]))],
        )
    }

    async fn refresh_with(
        state: &mut AuthenticationState,
        issuer: &str,
        trusted_audiences: &[&str],
        transport: &RefreshProvider,
    ) -> Result<()> {
        let configuration = oidc_configuration(issuer)
            .with_trusted_audiences(trusted_audiences.iter().copied())
            .unwrap();
        state
            .refresh(
                &configuration,
                "native-client",
                transport,
                CancellationHandle::new(),
            )
            .await
    }

    #[tokio::test]
    async fn refresh_rejects_an_id_token_whose_identity_differs_from_the_original() {
        let key = TestKey::rs256();
        let auth_time = unix_now() - 10;
        let original = key.sign(id_token_claims("user-123", Some(auth_time)));
        let other_issuer = {
            let mut claims = id_token_claims("user-123", Some(auth_time));
            claims["iss"] = serde_json::json!("https://other.example/");
            claims
        };
        let other_subject = id_token_claims("someone-else", Some(auth_time));
        let other_audience = {
            let mut claims = id_token_claims("user-123", Some(auth_time));
            claims["aud"] = serde_json::json!(["native-client", "another-client"]);
            claims["azp"] = serde_json::json!("native-client");
            claims
        };
        let other_auth_time = id_token_claims("user-123", Some(auth_time + 1));
        // The #260 reproduction: another subject, a new auth_time, and an azp.
        let reproduction = {
            let mut claims = id_token_claims("someone-else", Some(auth_time + 10));
            claims["azp"] = serde_json::json!("native-client");
            claims
        };
        for (issuer, trusted, refreshed, message) in [
            (
                "https://other.example/",
                None,
                other_issuer,
                "refreshed ID Token issuer does not match the original",
            ),
            (
                "https://issuer.example/",
                None,
                other_subject,
                "refreshed ID Token subject does not match the original",
            ),
            (
                "https://issuer.example/",
                None,
                other_audience.clone(),
                "ID Token contains an untrusted audience",
            ),
            (
                // Trusted additional audiences pass validation, so a changed
                // audience set is rejected by the identity merge instead.
                "https://issuer.example/",
                Some("another-client"),
                other_audience,
                "refreshed ID Token audience does not match the original",
            ),
            (
                "https://issuer.example/",
                None,
                other_auth_time,
                "refreshed ID Token auth_time does not match the original",
            ),
            (
                "https://issuer.example/",
                None,
                reproduction,
                "refreshed ID Token subject does not match the original",
            ),
        ] {
            let mut state = oidc_state(Some(original.clone()));
            let before = serde_json::to_value(&state).unwrap();
            // A Vec keeps the borrowed audience alive for the pending future.
            let trusted: Vec<&str> = trusted.into_iter().collect();
            let transport = refresh_transport(Some(&key.sign(refreshed)), &key);
            let result = refresh_with(&mut state, issuer, &trusted, &transport).await;
            assert!(
                matches!(result, Err(AuthError::InvalidIdToken(actual)) if actual == message),
                "{message}: {result:?}"
            );
            assert_eq!(serde_json::to_value(&state).unwrap(), before);
        }
    }

    #[tokio::test]
    async fn refresh_accepts_an_id_token_for_the_same_identity_and_keeps_the_auth_time() {
        let key = TestKey::rs256();
        let auth_time = unix_now() - 10;
        let original = key.sign(id_token_claims("user-123", Some(auth_time)));

        // Same claims, audience as a one-element array, and no auth_time.
        let mut refreshed_claims = id_token_claims("user-123", None);
        refreshed_claims["aud"] = serde_json::json!(["native-client"]);
        refreshed_claims["azp"] = serde_json::json!("native-client");
        let without_auth_time = key.sign(refreshed_claims.clone());
        let mut state = oidc_state(Some(original));
        let transport = refresh_transport(Some(&without_auth_time), &key);
        refresh_with(&mut state, "https://issuer.example/", &[], &transport)
            .await
            .unwrap();
        assert_eq!(
            state.token_response().id_token.as_deref(),
            Some(without_auth_time.as_str())
        );
        assert_eq!(
            serde_json::to_value(&state).unwrap()["id_token_claims"],
            serde_json::json!({
                "iss": "https://issuer.example/",
                "sub": "user-123",
                "aud": ["native-client"],
                "exp": refreshed_claims["exp"],
                "iat": refreshed_claims["iat"],
                "azp": "native-client",
                "auth_time": auth_time,
            })
        );

        // The original auth_time still applies to the next refresh.
        let same_auth_time = key.sign(id_token_claims("user-123", Some(auth_time)));
        let transport = refresh_transport(Some(&same_auth_time), &key);
        refresh_with(&mut state, "https://issuer.example/", &[], &transport)
            .await
            .unwrap();
        let other_auth_time = key.sign(id_token_claims("user-123", Some(auth_time + 1)));
        let transport = refresh_transport(Some(&other_auth_time), &key);
        assert!(matches!(
            refresh_with(&mut state, "https://issuer.example/", &[], &transport).await,
            Err(AuthError::InvalidIdToken(
                "refreshed ID Token auth_time does not match the original"
            ))
        ));
    }

    #[tokio::test]
    async fn refresh_applies_the_current_audience_trust_list() {
        let key = TestKey::rs256();
        let auth_time = unix_now() - 10;
        let mut original_claims = id_token_claims("user-123", Some(auth_time));
        original_claims["aud"] = serde_json::json!(["native-client", "https://trusted.example"]);
        let original = key.sign(original_claims.clone());
        let with_authorized_party = {
            let mut claims = original_claims.clone();
            claims["azp"] = serde_json::json!("native-client");
            key.sign(claims)
        };
        let without_authorized_party = key.sign(original_claims);

        // The configuration still trusts the additional audience, so the
        // refreshed token is accepted whether or not it carries azp.
        for token in [
            without_authorized_party.clone(),
            with_authorized_party.clone(),
        ] {
            let mut state = oidc_state(Some(original.clone()));
            let transport = refresh_transport(Some(&token), &key);
            refresh_with(
                &mut state,
                "https://issuer.example/",
                &["https://trusted.example"],
                &transport,
            )
            .await
            .unwrap();
            assert_eq!(
                state.token_response().id_token.as_deref(),
                Some(token.as_str())
            );
        }

        // The host no longer trusts the audience: the same refresh is
        // rejected during validation.
        let mut state = oidc_state(Some(original.clone()));
        let transport = refresh_transport(Some(&without_authorized_party), &key);
        assert!(matches!(
            refresh_with(&mut state, "https://issuer.example/", &[], &transport).await,
            Err(AuthError::InvalidIdToken(
                "ID Token contains an untrusted audience"
            ))
        ));
    }

    #[tokio::test]
    async fn refresh_without_an_id_token_keeps_the_original_claims() {
        let key = TestKey::rs256();
        let original = key.sign(id_token_claims("user-123", Some(unix_now() - 10)));
        let mut state = oidc_state(Some(original.clone()));
        let claims = serde_json::to_value(&state).unwrap()["id_token_claims"].clone();
        assert_eq!(claims["sub"], "user-123");

        let transport = refresh_transport(None, &key);
        refresh_with(&mut state, "https://issuer.example/", &[], &transport)
            .await
            .unwrap();
        assert_eq!(state.token_response().access_token, "new-access");
        assert_eq!(
            state.token_response().id_token.as_deref(),
            Some(original.as_str())
        );
        assert_eq!(
            serde_json::to_value(&state).unwrap()["id_token_claims"],
            claims
        );
    }

    #[tokio::test]
    async fn state_saved_without_claims_takes_them_from_its_stored_id_token() {
        let key = TestKey::rs256();
        let original = key.sign(id_token_claims("user-123", Some(unix_now() - 10)));
        let state = oidc_state(Some(original));
        let mut serialized = serde_json::to_value(&state).unwrap();
        let claims = serialized
            .as_object_mut()
            .unwrap()
            .remove("id_token_claims")
            .unwrap();

        let mut restored: AuthenticationState = serde_json::from_value(serialized).unwrap();
        assert_eq!(
            serde_json::to_value(&restored).unwrap()["id_token_claims"],
            claims
        );
        let other_subject = key.sign(id_token_claims("someone-else", None));
        let transport = refresh_transport(Some(&other_subject), &key);
        assert!(matches!(
            refresh_with(&mut restored, "https://issuer.example/", &[], &transport).await,
            Err(AuthError::InvalidIdToken(
                "refreshed ID Token subject does not match the original"
            ))
        ));
    }

    #[tokio::test]
    async fn state_saved_with_earlier_claims_keeps_their_auth_time_and_azp_baseline() {
        // After a refresh, the stored ID Token can omit auth_time and azp
        // while the earlier record still holds the original values.
        let key = TestKey::rs256();
        let auth_time = unix_now() - 10;
        let mut stored_claims = id_token_claims("user-123", None);
        stored_claims["acr"] = serde_json::json!("urn:example:loa:2");
        stored_claims["email"] = serde_json::json!("user@example.com");
        let state = oidc_state(Some(key.sign(stored_claims.clone())));
        let mut serialized = serde_json::to_value(&state).unwrap();
        serialized["id_token_claims"] = serde_json::json!({
            "iss": "https://issuer.example/",
            "sub": "user-123",
            "aud": ["native-client"],
            "azp": "native-client",
            "auth_time": auth_time,
        });

        let mut restored: AuthenticationState = serde_json::from_value(serialized).unwrap();
        assert_eq!(
            serde_json::to_value(&restored).unwrap()["id_token_claims"],
            serde_json::json!({
                "iss": "https://issuer.example/",
                "sub": "user-123",
                "aud": ["native-client"],
                "exp": stored_claims["exp"],
                "iat": stored_claims["iat"],
                "auth_time": auth_time,
                "acr": "urn:example:loa:2",
                "azp": "native-client",
                "additional_claims": {"email": "user@example.com"},
            })
        );

        let other_auth_time = key.sign(id_token_claims("user-123", Some(auth_time + 1)));
        let transport = refresh_transport(Some(&other_auth_time), &key);
        assert!(matches!(
            refresh_with(&mut restored, "https://issuer.example/", &[], &transport).await,
            Err(AuthError::InvalidIdToken(
                "refreshed ID Token auth_time does not match the original"
            ))
        ));

        let refreshed_claims = id_token_claims("user-123", None);
        let refreshed = key.sign(refreshed_claims.clone());
        let transport = refresh_transport(Some(&refreshed), &key);
        refresh_with(&mut restored, "https://issuer.example/", &[], &transport)
            .await
            .unwrap();
        let claims = restored.id_token_claims().unwrap();
        assert_eq!(claims.auth_time, Some(auth_time));
        assert_eq!(claims.azp.as_deref(), Some("native-client"));
        assert_eq!(claims.acr.as_deref(), Some("urn:example:loa:2"));
        assert_eq!(claims.exp, refreshed_claims["exp"].as_u64().unwrap());
        assert!(claims.additional_claims.is_empty());
    }

    #[tokio::test]
    async fn state_saved_with_an_unreadable_auth_time_keeps_the_other_claims() {
        // Versions up to 0.9.0 accepted ID Tokens without checking auth_time.
        let key = TestKey::rs256();
        let mut malformed_claims = id_token_claims("user-123", None);
        malformed_claims["auth_time"] = serde_json::json!("not-a-number");
        let malformed = key.sign(malformed_claims.clone());
        let duplicated_claims = id_token_claims("user-123", Some(1_000));
        let duplicated = serde_json::to_string(&duplicated_claims).unwrap();
        let duplicated = format!(
            "{},\"auth_time\":2000}}",
            duplicated.strip_suffix('}').unwrap()
        );
        let duplicated = key.sign_payload(duplicated.as_bytes());

        for (case, legacy, legacy_claims) in [
            ("malformed", malformed, malformed_claims),
            ("duplicated", duplicated, duplicated_claims),
        ] {
            let state = oidc_state(Some(legacy));
            let mut serialized = serde_json::to_value(&state).unwrap();
            serialized
                .as_object_mut()
                .unwrap()
                .remove("id_token_claims")
                .unwrap();

            let mut restored: AuthenticationState = serde_json::from_value(serialized).unwrap();
            let before = serde_json::to_value(&restored).unwrap();
            assert_eq!(
                before["id_token_claims"],
                serde_json::json!({
                    "iss": "https://issuer.example/",
                    "sub": "user-123",
                    "aud": ["native-client"],
                    "exp": legacy_claims["exp"],
                    "iat": legacy_claims["iat"],
                }),
                "{case} auth_time"
            );
            let other_subject = key.sign(id_token_claims("someone-else", None));
            let transport = refresh_transport(Some(&other_subject), &key);
            assert!(
                matches!(
                    refresh_with(&mut restored, "https://issuer.example/", &[], &transport).await,
                    Err(AuthError::InvalidIdToken(
                        "refreshed ID Token subject does not match the original"
                    ))
                ),
                "{case} auth_time"
            );
            assert_eq!(
                serde_json::to_value(&restored).unwrap(),
                before,
                "{case} auth_time"
            );
        }
    }

    #[tokio::test]
    async fn state_without_a_readable_id_token_records_the_next_validated_one() {
        let key = TestKey::rs256();
        for stored_id_token in [None, Some("old-id".to_owned())] {
            let state = oidc_state(stored_id_token);
            let serialized = serde_json::to_value(&state).unwrap();
            assert!(serialized.get("id_token_claims").is_none());
            let mut restored: AuthenticationState = serde_json::from_value(serialized).unwrap();

            let first = key.sign(id_token_claims("user-123", None));
            let transport = refresh_transport(Some(&first), &key);
            refresh_with(&mut restored, "https://issuer.example/", &[], &transport)
                .await
                .unwrap();
            assert_eq!(
                serde_json::to_value(&restored).unwrap()["id_token_claims"]["sub"],
                "user-123"
            );

            let other_subject = key.sign(id_token_claims("someone-else", None));
            let transport = refresh_transport(Some(&other_subject), &key);
            assert!(matches!(
                refresh_with(&mut restored, "https://issuer.example/", &[], &transport).await,
                Err(AuthError::InvalidIdToken(
                    "refreshed ID Token subject does not match the original"
                ))
            ));
        }
    }

    #[tokio::test]
    async fn id_token_claims_expose_the_validated_claims_and_follow_refresh() {
        let key = TestKey::rs256();
        let auth_time = unix_now() - 10;
        let mut original_claims = id_token_claims("user-123", Some(auth_time));
        original_claims["acr"] = serde_json::json!("urn:example:loa:2");
        original_claims["amr"] = serde_json::json!(["pwd", "otp"]);
        original_claims["email"] = serde_json::json!("user@example.com");
        let mut state = oidc_state(Some(key.sign(original_claims.clone())));
        let claims = state.id_token_claims().unwrap();
        assert_eq!(claims.iss, "https://issuer.example/");
        assert_eq!(claims.sub, "user-123");
        assert_eq!(claims.aud, ["native-client"]);
        assert_eq!(Some(claims.exp), original_claims["exp"].as_u64());
        assert_eq!(Some(claims.iat), original_claims["iat"].as_u64());
        assert_eq!(claims.auth_time, Some(auth_time));
        assert_eq!(claims.acr.as_deref(), Some("urn:example:loa:2"));
        assert_eq!(claims.amr, Some(vec!["pwd".to_owned(), "otp".to_owned()]));
        assert_eq!(claims.azp, None);
        assert_eq!(
            claims.additional_claims,
            BTreeMap::from([("email".to_owned(), serde_json::json!("user@example.com"))])
        );

        // A refreshed ID Token without auth_time, acr, and amr keeps the
        // original values and replaces the rest.
        let mut refreshed_claims = id_token_claims("user-123", None);
        refreshed_claims["exp"] = serde_json::json!(unix_now() + 600);
        refreshed_claims["email"] = serde_json::json!("new@example.com");
        let transport = refresh_transport(Some(&key.sign(refreshed_claims.clone())), &key);
        refresh_with(&mut state, "https://issuer.example/", &[], &transport)
            .await
            .unwrap();
        let claims = state.id_token_claims().unwrap();
        assert_eq!(Some(claims.exp), refreshed_claims["exp"].as_u64());
        assert_eq!(Some(claims.iat), refreshed_claims["iat"].as_u64());
        assert_eq!(claims.auth_time, Some(auth_time));
        assert_eq!(claims.acr.as_deref(), Some("urn:example:loa:2"));
        assert_eq!(claims.amr, Some(vec!["pwd".to_owned(), "otp".to_owned()]));
        assert_eq!(
            claims.additional_claims,
            BTreeMap::from([("email".to_owned(), serde_json::json!("new@example.com"))])
        );

        // Values the refreshed ID Token does carry replace the original ones.
        let mut refreshed_claims = id_token_claims("user-123", Some(auth_time));
        refreshed_claims["acr"] = serde_json::json!("urn:example:loa:3");
        refreshed_claims["amr"] = serde_json::json!(["hwk"]);
        let transport = refresh_transport(Some(&key.sign(refreshed_claims)), &key);
        refresh_with(&mut state, "https://issuer.example/", &[], &transport)
            .await
            .unwrap();
        let claims = state.id_token_claims().unwrap();
        assert_eq!(claims.acr.as_deref(), Some("urn:example:loa:3"));
        assert_eq!(claims.amr, Some(vec!["hwk".to_owned()]));
        assert!(claims.additional_claims.is_empty());

        // A refresh without an ID Token keeps the record, and the record
        // survives serialization.
        let before = state.id_token_claims().cloned();
        let transport = refresh_transport(None, &key);
        refresh_with(&mut state, "https://issuer.example/", &[], &transport)
            .await
            .unwrap();
        assert_eq!(state.id_token_claims().cloned(), before);
        let restored: AuthenticationState =
            serde_json::from_value(serde_json::to_value(&state).unwrap()).unwrap();
        assert_eq!(restored.id_token_claims().cloned(), before);
    }

    fn nested(depth: usize) -> Value {
        (0..depth).fold(serde_json::json!(0), |value, _| serde_json::json!([value]))
    }

    #[tokio::test]
    async fn claims_nested_up_to_the_saved_state_limit_restore_and_deeper_ones_are_rejected() {
        let key = TestKey::rs256();
        let auth_time = unix_now() - 10;
        let original = key.sign(id_token_claims("user-123", Some(auth_time)));
        let mut state = oidc_state(Some(original));

        // A claim nested to the limit is accepted, and the saved state
        // restores it.
        let mut deepest = id_token_claims("user-123", Some(auth_time));
        deepest["nested"] = nested(MAX_ADDITIONAL_CLAIM_DEPTH);
        let transport = refresh_transport(Some(&key.sign(deepest)), &key);
        refresh_with(&mut state, "https://issuer.example/", &[], &transport)
            .await
            .unwrap();
        assert_eq!(
            state.id_token_claims().unwrap().additional_claims["nested"],
            nested(MAX_ADDITIONAL_CLAIM_DEPTH)
        );
        let saved = serde_json::to_vec(&state).unwrap();
        let restored: AuthenticationState = serde_json::from_slice(&saved).unwrap();
        assert_eq!(restored.id_token_claims(), state.id_token_claims());

        // Saved claims nested too deeply for serde_json to read still let
        // the saved state restore: the claims come from the stored ID Token.
        let mut deeper_state = serde_json::to_value(&state).unwrap();
        deeper_state["id_token_claims"]["additional_claims"]["nested"] = nested(200);
        let deeper_state = serde_json::to_vec(&deeper_state).unwrap();
        assert!(serde_json::from_slice::<Value>(&deeper_state).is_err());
        let restored: AuthenticationState = serde_json::from_slice(&deeper_state).unwrap();
        let claims = restored.id_token_claims().unwrap();
        assert_eq!(claims.sub, "user-123");
        assert_eq!(claims.auth_time, Some(auth_time));
        assert_eq!(
            claims.additional_claims["nested"],
            nested(MAX_ADDITIONAL_CLAIM_DEPTH)
        );

        // An ID Token with a deeper claim is rejected and leaves the state
        // as it was.
        let mut too_deep = id_token_claims("user-123", Some(auth_time));
        too_deep["nested"] = nested(MAX_ADDITIONAL_CLAIM_DEPTH + 1);
        let too_deep = key.sign(too_deep);
        let before = serde_json::to_value(&state).unwrap();
        let transport = refresh_transport(Some(&too_deep), &key);
        let result = refresh_with(&mut state, "https://issuer.example/", &[], &transport).await;
        assert!(
            matches!(
                result,
                Err(AuthError::InvalidIdToken(
                    "ID Token claims are nested too deeply"
                ))
            ),
            "{result:?}"
        );
        assert_eq!(serde_json::to_value(&state).unwrap(), before);
    }

    #[tokio::test]
    async fn state_whose_stored_id_token_has_a_claim_too_deep_to_save_keeps_its_baseline() {
        // Earlier versions accepted and stored an ID Token with a claim
        // nested deeper than saved state can hold, and even with one nested
        // deeper than serde_json reads into a Value (127 levels), including
        // `acr` and `amr`, which they did not check.
        let key = TestKey::rs256();
        let auth_time = unix_now() - 10;
        let mut stored_claims = id_token_claims("user-123", Some(auth_time));
        stored_claims["acr"] = nested(200);
        stored_claims["amr"] = nested(200);
        stored_claims["email"] = serde_json::json!("user@example.com");
        stored_claims["nested"] = nested(MAX_ADDITIONAL_CLAIM_DEPTH + 1);
        stored_claims["unreadable"] = nested(200);
        let state = oidc_state(Some(key.sign(stored_claims.clone())));
        let mut without_claims = serde_json::to_value(&state).unwrap();
        without_claims
            .as_object_mut()
            .unwrap()
            .remove("id_token_claims");
        let mut earlier_claims = without_claims.clone();
        earlier_claims["id_token_claims"] = serde_json::json!({
            "iss": "https://issuer.example/",
            "sub": "user-123",
            "aud": ["native-client"],
            "auth_time": auth_time - 5,
        });

        for (case, saved, expected_auth_time) in [
            ("none", without_claims, auth_time),
            ("earlier", earlier_claims, auth_time - 5),
        ] {
            // The claims that cannot be read or saved are left out; the
            // identity, the readable authentication baseline, and the other
            // claims are kept, and the state can be saved and read back.
            let mut restored: AuthenticationState = serde_json::from_value(saved).unwrap();
            let claims = restored.id_token_claims().unwrap();
            assert_eq!(claims.sub, "user-123", "{case}");
            assert_eq!(claims.auth_time, Some(expected_auth_time), "{case}");
            assert_eq!(claims.acr, None, "{case}");
            assert_eq!(claims.amr, None, "{case}");
            assert_eq!(claims.exp, stored_claims["exp"].as_u64().unwrap(), "{case}");
            assert_eq!(
                claims.additional_claims,
                BTreeMap::from([("email".to_owned(), serde_json::json!("user@example.com"))]),
                "{case}"
            );
            let saved = serde_json::to_vec(&restored).unwrap();
            let reread: AuthenticationState = serde_json::from_slice(&saved).unwrap();
            assert_eq!(
                reread.id_token_claims(),
                restored.id_token_claims(),
                "{case}"
            );

            // Refresh still compares against the kept baseline.
            let other_subject = key.sign(id_token_claims("user-456", None));
            let transport = refresh_transport(Some(&other_subject), &key);
            assert!(
                matches!(
                    refresh_with(&mut restored, "https://issuer.example/", &[], &transport).await,
                    Err(AuthError::InvalidIdToken(
                        "refreshed ID Token subject does not match the original"
                    ))
                ),
                "{case}"
            );
            let other_auth_time =
                key.sign(id_token_claims("user-123", Some(expected_auth_time + 1)));
            let transport = refresh_transport(Some(&other_auth_time), &key);
            assert!(
                matches!(
                    refresh_with(&mut restored, "https://issuer.example/", &[], &transport).await,
                    Err(AuthError::InvalidIdToken(
                        "refreshed ID Token auth_time does not match the original"
                    ))
                ),
                "{case}"
            );
        }
    }

    #[test]
    fn state_restores_the_claims_from_its_id_token_when_none_or_older_ones_are_saved() {
        let key = TestKey::rs256();
        let mut claims = id_token_claims("user-123", Some(1_000));
        claims["acr"] = serde_json::json!("urn:example:loa:2");
        claims["email"] = serde_json::json!("user@example.com");
        let state = oidc_state(Some(key.sign(claims)));
        let expected = state.id_token_claims().cloned().unwrap();
        let serialized = serde_json::to_value(&state).unwrap();

        // State saved before #260 has no id_token_claims; state saved by the
        // first version that recorded them has no exp or iat.
        let mut without_claims = serialized.clone();
        without_claims
            .as_object_mut()
            .unwrap()
            .remove("id_token_claims");
        let mut earlier_claims = serialized.clone();
        earlier_claims["id_token_claims"] = serde_json::json!({
            "iss": "https://issuer.example/",
            "sub": "user-123",
            "aud": ["native-client"],
            "auth_time": 1_000,
        });
        for (case, saved) in [("none", without_claims), ("earlier", earlier_claims)] {
            let restored: AuthenticationState = serde_json::from_value(saved).unwrap();
            assert_eq!(restored.id_token_claims(), Some(&expected), "{case}");
            assert_eq!(
                serde_json::to_value(&restored).unwrap(),
                serialized,
                "{case}"
            );
        }

        let without_id_token = oidc_state(None);
        assert_eq!(without_id_token.id_token_claims(), None);
    }

    #[test]
    fn state_with_unreadable_current_claims_takes_them_from_its_id_token() {
        let key = TestKey::rs256();
        let state = oidc_state(Some(key.sign(id_token_claims("user-123", Some(1_000)))));
        let expected = state.id_token_claims().cloned().unwrap();
        let mut serialized = serde_json::to_value(&state).unwrap();

        // A current-form record (with exp and iat) whose amr cannot be read
        // is not migrated as an earlier record: its auth_time and azp are
        // not kept.
        let saved = &mut serialized["id_token_claims"];
        saved["auth_time"] = serde_json::json!(2_000);
        saved["azp"] = serde_json::json!("other-client");
        saved["amr"] = serde_json::json!("not-an-array");

        let restored: AuthenticationState = serde_json::from_value(serialized).unwrap();
        assert_eq!(restored.id_token_claims(), Some(&expected));
    }

    #[test]
    fn state_json_with_claims_round_trips_and_older_readers_ignore_them() {
        // The fields an older version of this library reads.
        #[derive(Deserialize)]
        struct PreviousAuthenticationState {
            token_response: TokenResponse,
            expires_at: Option<u64>,
            #[serde(default)]
            oidc_nonce: Option<String>,
        }

        let key = TestKey::rs256();
        let mut claims = id_token_claims("user-123", Some(1_000));
        claims["aud"] = serde_json::json!(["second", "native-client", "second"]);
        claims["azp"] = serde_json::json!("native-client");
        let state = AuthenticationState::new_with_oidc_nonce(
            TokenResponse {
                access_token: "access".to_owned(),
                token_type: "Bearer".to_owned(),
                expires_in: Some(60),
                refresh_token: Some("refresh".to_owned()),
                scope: None,
                id_token: Some(key.sign(claims.clone())),
                additional_parameters: BTreeMap::new(),
            },
            Some("nonce".to_owned()),
        )
        .unwrap();
        let serialized = serde_json::to_value(&state).unwrap();
        assert_eq!(
            serialized["id_token_claims"],
            serde_json::json!({
                "iss": "https://issuer.example/",
                "sub": "user-123",
                "aud": ["native-client", "second"],
                "exp": claims["exp"],
                "iat": claims["iat"],
                "azp": "native-client",
                "auth_time": 1_000,
            })
        );

        let restored: AuthenticationState = serde_json::from_value(serialized.clone()).unwrap();
        assert_eq!(serde_json::to_value(&restored).unwrap(), serialized);

        let previous: PreviousAuthenticationState =
            serde_json::from_value(serialized.clone()).unwrap();
        assert_eq!(previous.token_response.access_token, "access");
        assert_eq!(previous.expires_at, state.expires_at());
        assert_eq!(previous.oidc_nonce.as_deref(), Some("nonce"));
    }

    #[test]
    fn authentication_state_serializes_expiration() {
        let state = authentication_state();

        assert_eq!(state.expires_at(), Some(1_060));
        assert_eq!(state.is_expired_at(1_059), Some(false));
        assert_eq!(state.is_expired_at(1_060), Some(true));

        let serialized = serde_json::to_vec(&state).unwrap();
        let restored: AuthenticationState = serde_json::from_slice(&serialized).unwrap();
        assert_eq!(restored.expires_at(), Some(1_060));
        assert_eq!(
            restored.token_response().access_token,
            state.token_response().access_token
        );

        let token_response = TokenResponse {
            access_token: "access".to_owned(),
            token_type: "Bearer".to_owned(),
            expires_in: None,
            refresh_token: None,
            scope: None,
            id_token: None,
            additional_parameters: BTreeMap::new(),
        };
        let state_without_expiry = AuthenticationState::new_at(token_response, 1_000).unwrap();
        assert_eq!(state_without_expiry.expires_at(), None);
        assert_eq!(state_without_expiry.is_expired_at(2_000), None);
    }

    #[test]
    fn authorization_session_carries_nonce_into_serialized_authentication_state() {
        let session = request(&["openid"]).begin().unwrap();
        let state = session
            .authentication_state(TokenResponse {
                access_token: "access".to_owned(),
                token_type: "Bearer".to_owned(),
                expires_in: None,
                refresh_token: Some("refresh".to_owned()),
                scope: Some("openid".to_owned()),
                id_token: Some("validated-id-token".to_owned()),
                additional_parameters: BTreeMap::new(),
            })
            .unwrap();

        let serialized = serde_json::to_value(&state).unwrap();
        assert_eq!(
            serialized["oidc_nonce"],
            serde_json::json!(session.nonce().unwrap())
        );
        let restored: AuthenticationState = serde_json::from_value(serialized).unwrap();
        assert_eq!(
            serde_json::to_value(restored).unwrap()["oidc_nonce"],
            serde_json::json!(session.nonce().unwrap())
        );
    }

    #[tokio::test]
    async fn refresh_updates_tokens_and_retains_omitted_refresh_fields() {
        let mut state = authentication_state();
        let before = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let transport = test_transport(
            StatusCode::OK,
            br#"{
                "access_token":"new-access",
                "token_type":"Bearer",
                "expires_in":3600
            }"#,
        );
        let additional_parameters =
            BTreeMap::from([("audience".to_owned(), "https://api.example".to_owned())]);

        state
            .refresh_with_additional_parameters(
                &service_configuration(),
                "native-client",
                &additional_parameters,
                &transport,
                CancellationHandle::new(),
            )
            .await
            .unwrap();

        let request = transport.request.lock().unwrap().take().unwrap();
        let form: BTreeMap<_, _> = form_urlencoded::parse(&request.body).into_owned().collect();
        assert_eq!(request.method, Method::POST);
        assert_eq!(request.url.as_str(), "https://issuer.example/token");
        assert_eq!(
            form.get("grant_type").map(String::as_str),
            Some("refresh_token")
        );
        assert_eq!(
            form.get("refresh_token").map(String::as_str),
            Some("old-refresh")
        );
        assert_eq!(
            form.get("client_id").map(String::as_str),
            Some("native-client")
        );
        assert_eq!(
            form.get("audience").map(String::as_str),
            Some("https://api.example")
        );
        assert_eq!(state.token_response().access_token, "new-access");
        assert_eq!(
            state.token_response().refresh_token.as_deref(),
            Some("old-refresh")
        );
        assert_eq!(
            state.token_response().scope.as_deref(),
            Some("openid profile")
        );
        assert_eq!(state.token_response().id_token.as_deref(), Some("old-id"));
        let after = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let expires_at = state.expires_at().unwrap();
        assert!(expires_at >= before + 3_600 && expires_at <= after + 3_600);
    }

    #[tokio::test]
    async fn refresh_rotates_refresh_token_and_preserves_state_on_failure() {
        let mut state = authentication_state();
        let transport = test_transport(
            StatusCode::OK,
            br#"{
                "access_token":"new-access",
                "token_type":"Bearer",
                "refresh_token":"rotated-refresh"
            }"#,
        );
        state
            .refresh(
                &service_configuration(),
                "native-client",
                &transport,
                CancellationHandle::new(),
            )
            .await
            .unwrap();
        assert_eq!(
            state.token_response().refresh_token.as_deref(),
            Some("rotated-refresh")
        );

        let before = serde_json::to_value(&state).unwrap();
        let error_transport =
            test_transport(StatusCode::BAD_REQUEST, br#"{"error":"invalid_grant"}"#);
        assert!(matches!(
            state
                .refresh(
                    &service_configuration(),
                    "native-client",
                    &error_transport,
                    CancellationHandle::new(),
                )
                .await,
            Err(AuthError::AuthorizationServer { code, .. }) if code == "invalid_grant"
        ));
        assert_eq!(serde_json::to_value(&state).unwrap(), before);

        let invalid_response = test_transport(
            StatusCode::OK,
            br#"{
                "access_token":"new-access",
                "token_type":"Bearer",
                "refresh_token":""
            }"#,
        );
        assert!(matches!(
            state
                .refresh(
                    &service_configuration(),
                    "native-client",
                    &invalid_response,
                    CancellationHandle::new(),
                )
                .await,
            Err(AuthError::InvalidTokenResponse(
                "refresh_token must not be empty"
            ))
        ));
        assert_eq!(serde_json::to_value(&state).unwrap(), before);
    }

    #[tokio::test]
    async fn refresh_rejects_an_invalid_returned_id_token_without_updating_state() {
        let mut state = AuthenticationState::new_with_oidc_nonce(
            TokenResponse {
                access_token: "old-access".to_owned(),
                token_type: "Bearer".to_owned(),
                expires_in: None,
                refresh_token: Some("old-refresh".to_owned()),
                scope: Some("openid".to_owned()),
                id_token: Some("old-id".to_owned()),
                additional_parameters: BTreeMap::new(),
            },
            Some("original-nonce".to_owned()),
        )
        .unwrap();
        let before = serde_json::to_value(&state).unwrap();
        let configuration = service_configuration()
            .with_id_token_validation(
                Url::parse("https://issuer.example/").unwrap(),
                Url::parse("https://issuer.example/keys").unwrap(),
            )
            .unwrap();
        let transport = refresh_transport(Some("not.a.jwt"), &TestKey::rs256());

        assert!(matches!(
            state
                .refresh(
                    &configuration,
                    "native-client",
                    &transport,
                    CancellationHandle::new(),
                )
                .await,
            Err(AuthError::InvalidIdToken(
                "JWT header is malformed or unsupported"
            ))
        ));
        assert_eq!(serde_json::to_value(&state).unwrap(), before);
    }

    #[tokio::test]
    async fn refresh_does_not_send_the_refresh_token_when_the_jwks_is_unavailable() {
        let key = TestKey::rs256();
        let id_token = key.sign(id_token_claims("user-123", None));
        let unavailable = HttpResponse {
            status: StatusCode::SERVICE_UNAVAILABLE,
            headers: http::HeaderMap::new(),
            body: Vec::new(),
        };
        let provider = RefreshProvider::new(
            vec![rotated_response(Some(&id_token))],
            vec![
                Err(AuthError::Transport),
                Ok(unavailable),
                ok_response(jwks(&[&key])),
            ],
        );
        let mut state = oidc_state(Some(id_token));
        let before = serde_json::to_value(&state).unwrap();
        const ISSUER: &str = "https://issuer.example/";

        assert!(matches!(
            refresh_with(&mut state, ISSUER, &[], &provider).await,
            Err(AuthError::Transport)
        ));
        assert!(matches!(
            refresh_with(&mut state, ISSUER, &[], &provider).await,
            Err(AuthError::HttpStatus(StatusCode::SERVICE_UNAVAILABLE))
        ));
        assert_eq!(provider.methods(), [Method::GET, Method::GET]);
        assert_eq!(serde_json::to_value(&state).unwrap(), before);

        // The refresh token was not consumed, so a retry succeeds.
        refresh_with(&mut state, ISSUER, &[], &provider)
            .await
            .unwrap();
        assert_eq!(
            provider.methods(),
            [Method::GET, Method::GET, Method::GET, Method::POST]
        );
        assert_eq!(refresh_token(&state), Some("new-refresh"));
    }

    #[tokio::test]
    async fn refresh_validates_with_preloaded_keys_that_are_not_cacheable() {
        let key = TestKey::rs256();
        let id_token = key.sign(id_token_claims("user-123", None));
        for cache_control in ["no-store", "no-cache", "max-age=0"] {
            // A second JWKS request would find no scripted response.
            let provider = RefreshProvider::new(
                vec![rotated_response(Some(&id_token))],
                vec![jwks_response(&[&key], cache_control)],
            );
            let mut state = oidc_state(Some(id_token.clone()));
            refresh_with(&mut state, "https://issuer.example/", &[], &provider)
                .await
                .unwrap();
            assert_eq!(
                provider.methods(),
                [Method::GET, Method::POST],
                "{cache_control}"
            );
            assert_eq!(refresh_token(&state), Some("new-refresh"));
        }
    }

    #[tokio::test]
    async fn refresh_requests_the_jwks_again_for_a_key_that_was_not_preloaded() {
        let old_key = TestKey::es256("old");
        let new_key = TestKey::es256("new");
        let original = old_key.sign(id_token_claims("user-123", None));
        let rotated = new_key.sign(id_token_claims("user-123", None));
        for cache_control in ["max-age=300", "no-store"] {
            let provider = RefreshProvider::new(
                vec![
                    rotated_response(Some(&rotated)),
                    rotated_response(Some(&rotated)),
                ],
                vec![
                    jwks_response(&[&old_key], cache_control),
                    jwks_response(&[&old_key, &new_key], cache_control),
                    jwks_response(&[&old_key], cache_control),
                    Err(AuthError::Transport),
                ],
            );
            let mut state = oidc_state(Some(original.clone()));
            refresh_with(&mut state, "https://issuer.example/", &[], &provider)
                .await
                .unwrap();
            assert_eq!(
                provider.methods(),
                [Method::GET, Method::POST, Method::GET],
                "{cache_control}"
            );

            // The documented remaining case: this failure comes after the
            // rotation, and the new tokens are dropped.
            let mut state = oidc_state(Some(original.clone()));
            let before = serde_json::to_value(&state).unwrap();
            assert!(matches!(
                refresh_with(&mut state, "https://issuer.example/", &[], &provider).await,
                Err(AuthError::Transport)
            ));
            assert_eq!(serde_json::to_value(&state).unwrap(), before);
        }
    }

    #[tokio::test]
    async fn refresh_does_not_preload_the_jwks_without_an_id_token_or_an_issuer() {
        let id_token = TestKey::rs256().sign(id_token_claims("user-123", None));
        for (stored, configuration) in [
            (None, oidc_configuration("https://issuer.example/")),
            (Some(id_token), service_configuration()),
        ] {
            let provider = RefreshProvider::new(vec![rotated_response(None)], vec![]);
            let mut state = oidc_state(stored);
            state
                .refresh(
                    &configuration,
                    "native-client",
                    &provider,
                    CancellationHandle::new(),
                )
                .await
                .unwrap();
            assert_eq!(provider.methods(), [Method::POST]);
            assert_eq!(refresh_token(&state), Some("new-refresh"));
        }
    }

    #[tokio::test]
    async fn refresh_without_a_refresh_token_does_not_send_a_request() {
        let mut state = AuthenticationState::new_at(
            TokenResponse {
                access_token: "access".to_owned(),
                token_type: "Bearer".to_owned(),
                expires_in: None,
                refresh_token: None,
                scope: None,
                id_token: None,
                additional_parameters: BTreeMap::new(),
            },
            1_000,
        )
        .unwrap();
        let transport = test_transport(StatusCode::OK, br#"{}"#);

        assert!(matches!(
            state
                .refresh(
                    &service_configuration(),
                    "native-client",
                    &transport,
                    CancellationHandle::new(),
                )
                .await,
            Err(AuthError::InvalidInput(
                "authentication state has no refresh token"
            ))
        ));
        assert!(transport.request.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn refresh_rejects_reserved_additional_parameters_before_sending() {
        let mut state = authentication_state();
        let additional_parameters =
            BTreeMap::from([("client_secret".to_owned(), "not-allowed".to_owned())]);
        let transport = test_transport(StatusCode::OK, br#"{}"#);

        assert!(matches!(
            state
                .refresh_with_additional_parameters(
                    &service_configuration(),
                    "native-client",
                    &additional_parameters,
                    &transport,
                    CancellationHandle::new(),
                )
                .await,
            Err(AuthError::InvalidInput(
                "additional token parameter has an empty or reserved name"
            ))
        ));
        assert!(transport.request.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn refresh_rejects_every_reserved_extra_name_without_changing_state() {
        for name in RESERVED_TOKEN_PARAMETERS
            .iter()
            .copied()
            .chain(std::iter::once(""))
        {
            let transport = test_transport(StatusCode::OK, b"unused");
            let mut state = authentication_state();
            let before = serde_json::to_value(&state).unwrap();
            let parameters = BTreeMap::from([(name.to_owned(), "override".to_owned())]);
            assert!(matches!(
                state
                    .refresh_with_additional_parameters(
                        &service_configuration(),
                        "client",
                        &parameters,
                        &transport,
                        CancellationHandle::new()
                    )
                    .await,
                Err(AuthError::InvalidInput(_))
            ));
            assert_eq!(serde_json::to_value(&state).unwrap(), before);
            assert!(transport.request.lock().unwrap().is_none());
        }
    }

    #[test]
    fn token_response_rejects_duplicate_members_and_success_error_conflicts() {
        for body in [
            r#"{"access_token":"first","access_token":"second","token_type":"Bearer"}"#,
            r#"{"access_token":"first","access_\u0074oken":"second","token_type":"Bearer"}"#,
            r#"{"access_token":"value","token_type":"Bearer","expires_in":1,"expires_in":2}"#,
            r#"{"access_token":"value","token_type":"Bearer","extension":1,"extension":2}"#,
            r#"{"access_token":"value","token_type":"Bearer","error":"invalid_grant"}"#,
            r#"{"access_token":"value","token_type":"Bearer","error":null}"#,
            r#"[]"#,
            r#"{"access_token":"value","token_type":"Bearer"} {}"#,
        ] {
            assert!(
                matches!(
                    parse_token_response(body.as_bytes()),
                    Err(AuthError::InvalidTokenResponse(_))
                ),
                "accepted {body}"
            );
        }
    }

    #[test]
    fn token_response_preserves_nested_extension_values() {
        let response = parse_token_response(br#"{"access_token":"value","token_type":"Bearer","extension":{"items":[1,null,{"enabled":true}]}}"#).unwrap();
        assert_eq!(
            response.additional_parameters["extension"],
            serde_json::json!({"items": [1, null, {"enabled": true}]})
        );
    }
}
