use std::{
    collections::{BTreeMap, BTreeSet},
    time::{SystemTime, UNIX_EPOCH},
};

use url::Url;

use super::{
    http::{send_token_request, serialize_token_form},
    validation::{
        is_valid_oauth_error_text, parse_callback_query,
        reject_reserved_authorization_endpoint_parameters, validate_additional_token_parameter,
        validate_redirect_uri, validate_redirect_uri_match, validate_scope, CallbackQueryError,
        RESERVED_AUTHORIZATION_PARAMETERS,
    },
    AuthenticationState, ServiceConfiguration, TokenResponse,
};
use crate::{
    id_token::{auth_time_within_max_age, validate_id_token_if_present, JwksCache},
    pkce::{random_token, PkcePair},
    AuthError, CancellationHandle, HttpTransport, Result,
};

/// Parameters used to create an Authorization Code + PKCE request.
///
/// ```
/// use native_oidc::{AuthorizationRequest, ServiceConfiguration};
/// use url::Url;
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let configuration = ServiceConfiguration::new(
///     Url::parse("https://issuer.example/authorize")?,
///     Url::parse("https://issuer.example/token")?,
/// )?;
/// let session = AuthorizationRequest::new(
///     configuration,
///     "native-client",
///     Url::parse("com.example.app:/oauth/callback")?,
///     vec!["profile".to_owned()],
/// )?
/// .begin()?;
/// let authorization_url = session.authorization_url();
/// # let _ = authorization_url;
/// # Ok(())
/// # }
/// ```
pub struct AuthorizationRequest {
    configuration: ServiceConfiguration,
    client_id: String,
    redirect_uri: Url,
    scopes: Vec<String>,
    additional_parameters: BTreeMap<String, String>,
    additional_token_parameters: BTreeMap<String, String>,
    max_age: Option<u64>,
}

impl AuthorizationRequest {
    /// Creates an authorization request.
    ///
    /// Requests containing the `openid` scope require issuer and JWKS
    /// configuration so returned ID Tokens can be validated. A configuration
    /// that requires the authorization response `iss` parameter (RFC 9207)
    /// requires an issuer to compare it with.
    pub fn new(
        configuration: ServiceConfiguration,
        client_id: impl Into<String>,
        redirect_uri: Url,
        scopes: Vec<String>,
    ) -> Result<Self> {
        let client_id = client_id.into();
        if client_id.trim().is_empty() {
            return Err(AuthError::InvalidInput("client ID must not be empty"));
        }

        validate_redirect_uri(&redirect_uri)?;
        for scope in &scopes {
            validate_scope(scope)?;
        }
        if scopes.iter().any(|scope| scope == "openid")
            && (configuration.issuer.is_none() || configuration.jwks_uri.is_none())
        {
            return Err(AuthError::InvalidInput(
                "OIDC issuer and JWKS endpoint are required to validate ID Tokens",
            ));
        }
        if configuration.authorization_response_iss_parameter_supported
            && configuration.issuer.is_none()
        {
            return Err(AuthError::InvalidInput(
                "an issuer is required to validate the authorization response iss",
            ));
        }

        Ok(Self {
            configuration,
            client_id,
            redirect_uri,
            scopes,
            additional_parameters: BTreeMap::new(),
            additional_token_parameters: BTreeMap::new(),
            max_age: None,
        })
    }

    /// Adds a provider-specific authorization request parameter.
    pub fn with_additional_parameter(
        mut self,
        name: impl Into<String>,
        value: impl Into<String>,
    ) -> Result<Self> {
        let name = name.into();
        if name.is_empty() || RESERVED_AUTHORIZATION_PARAMETERS.contains(&name.as_str()) {
            return Err(AuthError::InvalidInput(
                "additional parameter has an empty or reserved name",
            ));
        }

        self.additional_parameters.insert(name, value.into());
        Ok(self)
    }

    /// Sets the `max_age` authorization request parameter, in seconds.
    ///
    /// When set, the returned ID Token must contain an `auth_time` claim, and
    /// the code exchange is rejected when that claim shows the end-user was
    /// authenticated more than `max_age` seconds ago, plus the library's
    /// clock-skew leeway. Calling this method again replaces the previous
    /// value.
    pub fn with_max_age(mut self, seconds: u64) -> Self {
        self.max_age = Some(seconds);
        self
    }

    /// Adds a provider-specific parameter to the token exchange request.
    pub fn with_additional_token_parameter(
        mut self,
        name: impl Into<String>,
        value: impl Into<String>,
    ) -> Result<Self> {
        let name = name.into();
        validate_additional_token_parameter(&name)?;
        self.additional_token_parameters.insert(name, value.into());
        Ok(self)
    }

    /// Generates state, an optional OIDC nonce, and an S256 PKCE challenge.
    pub fn begin(self) -> Result<AuthorizationSession> {
        let mut authorization_url = self.configuration.authorization_endpoint.clone();
        reject_reserved_authorization_endpoint_parameters(&authorization_url)?;

        let state = random_token()?;
        let nonce = if self.scopes.iter().any(|scope| scope == "openid") {
            Some(random_token()?)
        } else {
            None
        };
        let pkce = PkcePair::generate()?;

        {
            let mut query = authorization_url.query_pairs_mut();
            query.append_pair("response_type", "code");
            query.append_pair("client_id", &self.client_id);
            query.append_pair("redirect_uri", self.redirect_uri.as_str());
            if !self.scopes.is_empty() {
                query.append_pair("scope", &self.scopes.join(" "));
            }
            query.append_pair("state", &state);
            if let Some(nonce) = &nonce {
                query.append_pair("nonce", nonce);
            }
            if let Some(max_age) = self.max_age {
                query.append_pair("max_age", &max_age.to_string());
            }
            query.append_pair("code_challenge", pkce.challenge());
            query.append_pair("code_challenge_method", "S256");
            for (name, value) in self.additional_parameters {
                query.append_pair(&name, &value);
            }
        }

        Ok(AuthorizationSession {
            authorization_url,
            redirect_uri: self.redirect_uri,
            token_endpoint: self.configuration.token_endpoint,
            oidc_issuer: self.configuration.issuer,
            jwks_uri: self.configuration.jwks_uri,
            jwks_cache: self.configuration.jwks_cache,
            trusted_audiences: self.configuration.trusted_audiences.clone(),
            client_id: self.client_id,
            additional_token_parameters: self.additional_token_parameters,
            state,
            nonce,
            pkce,
            authorization_response_iss_parameter_supported: self
                .configuration
                .authorization_response_iss_parameter_supported,
            max_age: self.max_age,
        })
    }
}

/// A prepared authorization request and the session data needed to finish it.
pub struct AuthorizationSession {
    authorization_url: Url,
    redirect_uri: Url,
    token_endpoint: Url,
    oidc_issuer: Option<String>,
    jwks_uri: Option<Url>,
    jwks_cache: JwksCache,
    trusted_audiences: BTreeSet<String>,
    client_id: String,
    additional_token_parameters: BTreeMap<String, String>,
    state: String,
    nonce: Option<String>,
    pkce: PkcePair,
    /// From the configuration (RFC 9207): whether the authorization server
    /// provides `iss` in authorization responses, as read from the discovery
    /// metadata or required by the host.
    authorization_response_iss_parameter_supported: bool,
    /// The `max_age` authorization request parameter in seconds, or `None` when
    /// the host did not set it. When set, the code exchange rejects an ID Token
    /// whose `auth_time` is missing or too old.
    max_age: Option<u64>,
}

impl AuthorizationSession {
    /// Returns the URL to open in an external user agent.
    pub fn authorization_url(&self) -> &Url {
        &self.authorization_url
    }

    /// Returns the generated OIDC nonce, or `None` when `openid` was not requested.
    pub fn nonce(&self) -> Option<&str> {
        self.nonce.as_deref()
    }

    /// Creates authentication state while retaining this session's OIDC nonce.
    ///
    /// Prefer this method over [`AuthenticationState::new`] after a successful
    /// code exchange so the nonce remains available during later refreshes.
    pub fn authentication_state(
        &self,
        token_response: TokenResponse,
    ) -> Result<AuthenticationState> {
        AuthenticationState::new_with_oidc_nonce(token_response, self.nonce.clone())
    }

    /// Validates a callback URL and extracts its authorization response.
    ///
    /// The redirect URI and state must match this session. The `iss`
    /// parameter must exactly equal this session's configured issuer, by
    /// simple string comparison (RFC 9207 §2.4); a callback without `iss`
    /// is rejected when the discovery metadata says the authorization
    /// server supports the parameter. When no issuer is configured the
    /// parameter cannot be validated and is exposed unvalidated through
    /// [`AuthorizationResponse::additional_parameters`]. A response whose
    /// `iss` does not match is rejected as invalid even when it carries an
    /// OAuth error: RFC 9207 §2.4 does not allow assuming the error
    /// originates from the intended authorization server, so its error
    /// text is not surfaced as one. An OAuth error whose `error`,
    /// `error_description`, or `error_uri` text is not printable ASCII is
    /// likewise rejected as invalid: like token errors, its provider text is
    /// only surfaced when it cannot inject control characters. Errors with
    /// valid text are returned as [`AuthError::AuthorizationServer`].
    pub fn parse_redirect(&self, redirect: &Url) -> Result<AuthorizationResponse> {
        validate_redirect_uri_match(&self.redirect_uri, redirect)?;
        let mut parameters =
            parse_callback_query(redirect, &self.redirect_uri, |error| match error {
                CallbackQueryError::InvalidEncoding => AuthError::InvalidAuthorizationResponse(
                    "response query has invalid percent encoding or UTF-8",
                ),
                CallbackQueryError::DuplicateParameter => AuthError::InvalidAuthorizationResponse(
                    "response contains a duplicate parameter",
                ),
                CallbackQueryError::FixedQueryMismatch => {
                    AuthError::InvalidAuthorizationResponse("redirect URI query does not match")
                }
            })?;

        if parameters.get("state").map(String::as_str) != Some(self.state.as_str()) {
            return Err(AuthError::InvalidAuthorizationResponse("state mismatch"));
        }
        parameters.remove("state");

        match parameters.remove("iss") {
            Some(value) => {
                match self.oidc_issuer.as_deref() {
                    // RFC 9207 §2.4: simple string comparison against the
                    // issuer identifier of the expected authorization server.
                    Some(expected) if value != expected => {
                        return Err(AuthError::InvalidAuthorizationResponse(
                            "iss does not match the configured issuer",
                        ))
                    }
                    // A validated `iss` is consumed: it is a protocol
                    // parameter, not an additional one.
                    Some(_) => {}
                    // Without a configured issuer the client cannot validate
                    // the parameter, so it is exposed unvalidated.
                    None => {
                        parameters.insert("iss".to_owned(), value);
                    }
                }
            }
            // RFC 9207 §2.4: reject responses without `iss` from servers
            // that support the parameter.
            None if self.authorization_response_iss_parameter_supported => {
                return Err(AuthError::InvalidAuthorizationResponse(
                    "iss is required by the authorization server",
                ))
            }
            None => {}
        }

        let code = parameters.remove("code");
        let error = parameters.remove("error");
        if code.is_some() && error.is_some() {
            return Err(AuthError::InvalidAuthorizationResponse(
                "response contains both code and error",
            ));
        }
        if let Some(code) = code {
            if code.is_empty() {
                return Err(AuthError::InvalidAuthorizationResponse(
                    "authorization code must not be empty",
                ));
            }
            return Ok(AuthorizationResponse {
                code,
                state: self.state.clone(),
                additional_parameters: parameters,
            });
        }
        if let Some(code) = error {
            if code.is_empty() {
                return Err(AuthError::InvalidAuthorizationResponse(
                    "authorization error must not be empty",
                ));
            }
            let description = parameters.remove("error_description");
            if !is_valid_oauth_error_text(&code)
                || description
                    .as_deref()
                    .is_some_and(|description| !is_valid_oauth_error_text(description))
                || parameters
                    .get("error_uri")
                    .is_some_and(|uri| !is_valid_oauth_error_text(uri) || uri.contains(' '))
            {
                // Like token errors, limit error text to the RFC 6749
                // character set: newline and other control characters or
                // non-ASCII text from the provider could otherwise reach an
                // error message on any surface. Invalid text makes the whole
                // response invalid instead of surfacing part of it.
                return Err(AuthError::InvalidAuthorizationResponse(
                    "authorization response error text contains invalid characters",
                ));
            }
            return Err(AuthError::AuthorizationServer { code, description });
        }

        Err(AuthError::InvalidAuthorizationResponse(
            "response contains neither code nor error",
        ))
    }

    /// Exchanges a validated authorization code and verifies any returned ID Token.
    pub async fn exchange_code(
        &self,
        transport: &dyn HttpTransport,
        response: &AuthorizationResponse,
        cancellation: CancellationHandle,
    ) -> Result<TokenResponse> {
        if response.state != self.state {
            return Err(AuthError::InvalidAuthorizationResponse(
                "authorization response belongs to a different session",
            ));
        }
        if self.nonce.is_some() && (self.oidc_issuer.is_none() || self.jwks_uri.is_none()) {
            return Err(AuthError::InvalidInput(
                "OIDC issuer and JWKS endpoint are required to validate ID Tokens",
            ));
        }

        let body = serialize_token_form(
            &[
                ("grant_type", "authorization_code"),
                ("code", &response.code),
                ("redirect_uri", self.redirect_uri.as_str()),
                ("client_id", &self.client_id),
                ("code_verifier", self.pkce.verifier()),
            ],
            &self.additional_token_parameters,
        );
        let token_response =
            send_token_request(&self.token_endpoint, body, transport, cancellation.clone()).await?;
        if self.nonce.is_some() && token_response.id_token.is_none() {
            return Err(AuthError::InvalidIdToken(
                "openid token response is missing an ID Token",
            ));
        }
        let claims = validate_id_token_if_present(
            token_response.id_token.as_deref(),
            self.oidc_issuer.as_deref(),
            self.jwks_uri.as_ref(),
            &self.client_id,
            self.nonce.as_deref(),
            self.nonce.is_some(),
            &self.trusted_audiences,
            &self.jwks_cache,
            transport,
            cancellation,
        )
        .await?;
        if let Some(max_age) = self.max_age {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_secs())
                .map_err(|_| AuthError::Clock)?;
            auth_time_within_max_age(claims.as_ref(), max_age, now)?;
        }
        Ok(token_response)
    }
}

/// A validated authorization callback containing an authorization code.
pub struct AuthorizationResponse {
    code: String,
    state: String,
    additional_parameters: BTreeMap<String, String>,
}

impl AuthorizationResponse {
    /// Returns the authorization code.
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Returns the state matched against the originating session.
    pub fn state(&self) -> &str {
        &self.state
    }

    /// Returns unrecognized response parameters without interpreting them.
    ///
    /// A validated `iss` parameter is consumed by the session's issuer
    /// check and is not included; when the session has no configured
    /// issuer, an `iss` parameter is included unvalidated.
    pub fn additional_parameters(&self) -> &BTreeMap<String, String> {
        &self.additional_parameters
    }
}

#[cfg(test)]
mod tests {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    use http::{Method, StatusCode};
    use sha2::{Digest, Sha256};

    use url::form_urlencoded;

    use super::*;
    use crate::authorization::{test_support::*, validation::RESERVED_TOKEN_PARAMETERS};

    #[test]
    fn openid_authorization_requires_validation_endpoints_before_browser_launch() {
        assert!(matches!(
            AuthorizationRequest::new(
                service_configuration(),
                "native-client",
                Url::parse("com.example.app:/oauth2redirect").unwrap(),
                vec!["openid".to_owned()],
            ),
            Err(AuthError::InvalidInput(
                "OIDC issuer and JWKS endpoint are required to validate ID Tokens"
            ))
        ));
    }

    #[test]
    fn authorization_request_uses_code_and_s256_pkce() {
        let session = request(&["openid", "profile"]).begin().unwrap();
        let parameters: BTreeMap<_, _> = session
            .authorization_url()
            .query_pairs()
            .into_owned()
            .collect();

        assert_eq!(
            parameters.get("response_type").map(String::as_str),
            Some("code")
        );
        assert_eq!(
            parameters.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        assert_eq!(parameters.get("nonce").map(String::as_str), session.nonce());
        assert_eq!(
            parameters.get("scope").map(String::as_str),
            Some("openid profile")
        );
        assert_eq!(
            parameters.get("redirect_uri").map(String::as_str),
            Some("com.example.app:/oauth2redirect")
        );
    }

    #[test]
    fn authorization_response_requires_matching_redirect_and_state() {
        let session = request(&["openid"]).begin().unwrap();
        let state = &session.state;
        let redirect = Url::parse(&format!(
            "com.example.app:/oauth2redirect?code=auth-code&state={state}&provider_hint=tenant"
        ))
        .unwrap();

        let response = session.parse_redirect(&redirect).unwrap();
        assert_eq!(response.code(), "auth-code");
        assert_eq!(
            response
                .additional_parameters
                .get("provider_hint")
                .map(String::as_str),
            Some("tenant")
        );
    }

    #[test]
    fn authorization_response_rejects_mismatched_state_and_redirect_uri() {
        let session = request(&["openid"]).begin().unwrap();
        let wrong_state =
            Url::parse("com.example.app:/oauth2redirect?code=auth-code&state=wrong").unwrap();
        assert!(matches!(
            session.parse_redirect(&wrong_state),
            Err(AuthError::InvalidAuthorizationResponse("state mismatch"))
        ));

        let wrong_path =
            Url::parse("com.example.app:/different?code=auth-code&state=state").unwrap();
        assert!(matches!(
            session.parse_redirect(&wrong_path),
            Err(AuthError::InvalidAuthorizationResponse(
                "redirect URI does not match the request"
            ))
        ));
    }

    fn issuer_query(iss: &str) -> String {
        let mut serializer = form_urlencoded::Serializer::new(String::new());
        serializer.append_pair("iss", iss);
        serializer.finish()
    }

    fn redirect_with_query(session: &AuthorizationSession, query: &str) -> Url {
        let state = session.state.as_str();
        Url::parse(&format!(
            "com.example.app:/oauth2redirect?{query}&state={state}"
        ))
        .unwrap()
    }

    #[test]
    fn callback_iss_is_checked_by_exact_string_comparison() {
        let session = request(&["openid"]).begin().unwrap();
        let issuer = session.oidc_issuer.clone().unwrap();

        // A matching iss is accepted and consumed, not exposed as an
        // additional parameter.
        let matching = redirect_with_query(
            &session,
            &format!("code=auth-code&{}", issuer_query(&issuer)),
        );
        let response = session.parse_redirect(&matching).unwrap();
        assert_eq!(response.code(), "auth-code");
        assert!(!response.additional_parameters.contains_key("iss"));

        // A matching iss on an error response is accepted, and the error is
        // still reported as an authorization server error.
        let matching_error = redirect_with_query(
            &session,
            &format!("error=access_denied&{}", issuer_query(&issuer)),
        );
        assert!(matches!(
            session.parse_redirect(&matching_error),
            Err(AuthError::AuthorizationServer { code, .. })
                if code == "access_denied"
        ));

        // A mismatched iss is rejected as an invalid response, on both a
        // success and an error response.
        for query in [
            format!(
                "code=auth-code&{}",
                issuer_query("https://attacker.example")
            ),
            format!(
                "error=access_denied&error_description=for&{}",
                issuer_query("https://attacker.example")
            ),
        ] {
            let redirect = redirect_with_query(&session, &query);
            assert!(
                matches!(
                    session.parse_redirect(&redirect),
                    Err(AuthError::InvalidAuthorizationResponse(
                        "iss does not match the configured issuer"
                    ))
                ),
                "accepted {query}"
            );
        }

        // The comparison is an exact string comparison, so a trailing slash
        // difference is a mismatch.
        let without_slash = redirect_with_query(
            &session,
            &format!("code=auth-code&{}", issuer_query("https://issuer.example")),
        );
        assert!(matches!(
            session.parse_redirect(&without_slash),
            Err(AuthError::InvalidAuthorizationResponse(
                "iss does not match the configured issuer"
            ))
        ));
    }

    #[test]
    fn callback_iss_is_validated_only_when_an_issuer_is_configured() {
        // Without a configured issuer, an iss parameter cannot be validated
        // and stays exposed as an additional parameter.
        let session = AuthorizationRequest::new(
            service_configuration(),
            "native-client",
            Url::parse("com.example.app:/oauth2redirect").unwrap(),
            vec![],
        )
        .unwrap()
        .begin()
        .unwrap();
        assert!(session.oidc_issuer.is_none());
        let redirect = redirect_with_query(
            &session,
            &format!(
                "code=auth-code&{}",
                issuer_query("https://elsewhere.example")
            ),
        );
        let response = session.parse_redirect(&redirect).unwrap();
        assert_eq!(
            response
                .additional_parameters
                .get("iss")
                .map(String::as_str),
            Some("https://elsewhere.example")
        );

        // With a configured issuer, and neither metadata support nor a host
        // requirement, a missing iss is accepted and a matching one is
        // consumed.
        let configuration = service_configuration()
            .with_id_token_validation(
                "https://issuer.example/",
                Url::parse("https://issuer.example/keys").unwrap(),
            )
            .unwrap();
        let session = AuthorizationRequest::new(
            configuration,
            "native-client",
            Url::parse("com.example.app:/oauth2redirect").unwrap(),
            vec![],
        )
        .unwrap()
        .begin()
        .unwrap();
        let without_iss = Url::parse(&format!(
            "com.example.app:/oauth2redirect?code=auth-code&state={}",
            session.state
        ))
        .unwrap();
        session.parse_redirect(&without_iss).unwrap();
        let issuer = session.oidc_issuer.clone().unwrap();
        let redirect = redirect_with_query(
            &session,
            &format!("code=auth-code&{}", issuer_query(&issuer)),
        );
        let response = session.parse_redirect(&redirect).unwrap();
        assert!(!response.additional_parameters.contains_key("iss"));
    }

    #[test]
    fn callback_rejects_missing_iss_when_the_server_supports_the_parameter() {
        // The flag discovery sets from the metadata.
        let mut configuration = service_configuration()
            .with_id_token_validation(
                "https://issuer.example/",
                Url::parse("https://issuer.example/keys").unwrap(),
            )
            .unwrap();
        configuration.authorization_response_iss_parameter_supported = true;

        let session = AuthorizationRequest::new(
            configuration,
            "native-client",
            Url::parse("com.example.app:/oauth2redirect").unwrap(),
            vec![],
        )
        .unwrap()
        .begin()
        .unwrap();

        for query in ["code=auth-code", "error=access_denied"] {
            let redirect = redirect_with_query(&session, query);
            assert!(
                matches!(
                    session.parse_redirect(&redirect),
                    Err(AuthError::InvalidAuthorizationResponse(
                        "iss is required by the authorization server"
                    ))
                ),
                "accepted {query}"
            );
        }
    }

    #[test]
    fn callback_requires_iss_when_an_explicit_configuration_requires_it() {
        let configuration = service_configuration()
            .with_id_token_validation(
                "https://issuer.example/",
                Url::parse("https://issuer.example/keys").unwrap(),
            )
            .unwrap()
            .with_authorization_response_iss_required();
        let session = AuthorizationRequest::new(
            configuration,
            "native-client",
            Url::parse("com.example.app:/oauth2redirect").unwrap(),
            vec![],
        )
        .unwrap()
        .begin()
        .unwrap();

        // Code and error responses without iss are rejected.
        for query in ["code=auth-code", "error=access_denied"] {
            let redirect = redirect_with_query(&session, query);
            assert!(
                matches!(
                    session.parse_redirect(&redirect),
                    Err(AuthError::InvalidAuthorizationResponse(
                        "iss is required by the authorization server"
                    ))
                ),
                "accepted {query}"
            );
        }

        // A matching iss is accepted and consumed.
        let redirect = redirect_with_query(
            &session,
            &format!("code=auth-code&{}", issuer_query("https://issuer.example/")),
        );
        let response = session.parse_redirect(&redirect).unwrap();
        assert_eq!(response.code, "auth-code");
        assert!(!response.additional_parameters.contains_key("iss"));

        // A mismatching iss is still rejected.
        let redirect = redirect_with_query(
            &session,
            &format!(
                "code=auth-code&{}",
                issuer_query("https://elsewhere.example/")
            ),
        );
        assert!(matches!(
            session.parse_redirect(&redirect),
            Err(AuthError::InvalidAuthorizationResponse(
                "iss does not match the configured issuer"
            ))
        ));
    }

    #[test]
    fn requiring_iss_needs_a_configured_issuer_in_any_builder_order() {
        let new_request = |configuration| {
            AuthorizationRequest::new(
                configuration,
                "native-client",
                Url::parse("com.example.app:/oauth2redirect").unwrap(),
                vec![],
            )
        };

        // Without an issuer, an iss could not be validated: rejected.
        assert!(matches!(
            new_request(service_configuration().with_authorization_response_iss_required()),
            Err(AuthError::InvalidInput(
                "an issuer is required to validate the authorization response iss"
            ))
        ));

        // The issuer may be configured before or after the requirement.
        let issuer_after = service_configuration()
            .with_authorization_response_iss_required()
            .with_id_token_validation(
                "https://issuer.example/",
                Url::parse("https://issuer.example/keys").unwrap(),
            )
            .unwrap();
        let issuer_before = service_configuration()
            .with_id_token_validation(
                "https://issuer.example/",
                Url::parse("https://issuer.example/keys").unwrap(),
            )
            .unwrap()
            .with_authorization_response_iss_required();
        for configuration in [issuer_after, issuer_before] {
            let session = new_request(configuration).unwrap().begin().unwrap();
            let redirect = redirect_with_query(&session, "code=auth-code");
            assert!(matches!(
                session.parse_redirect(&redirect),
                Err(AuthError::InvalidAuthorizationResponse(
                    "iss is required by the authorization server"
                ))
            ));
        }
    }

    #[test]
    fn callback_rejects_empty_duplicate_and_malformed_parameters() {
        let session = request(&[]).begin().unwrap();
        for query in [
            "code=&state=STATE",
            "error=&state=STATE",
            "state=STATE",
            "code=value",
            "code=value&state=",
            "code=value&state=STATE&%73tate=STATE",
            "code=value&state=STATE&extension=1&extension=2",
            "code=value&state=STATE&error=",
            "error=denied&state=wrong",
            "code=%&state=STATE",
            "code=%2&state=STATE",
            "code=%GG&state=STATE",
            "code=%FF&state=STATE",
            "code=%C0%AF&state=STATE",
            "code=value&state=STATE&ext=%ED%A0%80",
            "code=value&state=STATE&%FF=extension",
        ] {
            let callback = Url::parse(&format!(
                "com.example.app:/oauth2redirect?{}",
                query.replace("STATE", session.state.as_str())
            ))
            .unwrap();
            assert!(
                matches!(
                    session.parse_redirect(&callback),
                    Err(AuthError::InvalidAuthorizationResponse(_))
                ),
                "accepted {query}"
            );
        }
        let callback = Url::parse(&format!(
            "com.example.app:/oauth2redirect?code=a%2Bb%25&state={}&ext=%E6%97%A5%E6%9C%AC+text",
            session.state.as_str()
        ))
        .unwrap();
        let response = session.parse_redirect(&callback).unwrap();
        assert_eq!(response.code(), "a+b%");
        assert_eq!(response.additional_parameters["ext"], "日本 text");
    }

    /// Percent-encodes the given field-value pairs as a callback query.
    fn callback_error_query(fields: &[(&str, &str)]) -> String {
        let mut serializer = form_urlencoded::Serializer::new(String::new());
        for (name, value) in fields {
            serializer.append_pair(name, value);
        }
        serializer.finish()
    }

    #[test]
    fn callback_error_text_is_limited_to_the_rfc_6749_character_set() {
        let session = request(&["openid"]).begin().unwrap();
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
                let query = callback_error_query(&case);
                let redirect = redirect_with_query(&session, &query);
                assert!(
                    matches!(
                        session.parse_redirect(&redirect),
                        Err(AuthError::InvalidAuthorizationResponse(
                            "authorization response error text contains invalid characters"
                        ))
                    ),
                    "{field}={value:?} must be rejected"
                );
            }
        }
        // Valid printable-ASCII error text is still surfaced as an
        // authorization server error; the error_uri is validated, not
        // returned.
        let redirect = redirect_with_query(
            &session,
            "error=access_denied&error_description=Denied&error_uri=https%3A%2F%2Fissuer.example%2Fhelp",
        );
        assert!(matches!(
            session.parse_redirect(&redirect),
            Err(AuthError::AuthorizationServer { code, description: Some(description) })
                if code == "access_denied" && description == "Denied"
        ));
    }

    #[test]
    fn callback_requires_registered_components_and_fixed_query() {
        let configuration = service_configuration();
        let session = AuthorizationRequest::new(
            configuration,
            "client",
            Url::parse("https://app.example:8443/callback?tenant=one").unwrap(),
            vec![],
        )
        .unwrap()
        .begin()
        .unwrap();
        for target in [
            "http://app.example:8443/callback?tenant=one",
            "https://other.example:8443/callback?tenant=one",
            "https://app.example/callback?tenant=one",
            "https://app.example:8443/other?tenant=one",
            "https://app.example:8443/callback?tenant=two",
            "https://app.example:8443/callback?other=one",
            "https://user@app.example:8443/callback?tenant=one",
        ] {
            let callback = Url::parse(&format!(
                "{target}&code=value&state={}",
                session.state.as_str()
            ))
            .unwrap();
            assert!(
                matches!(
                    session.parse_redirect(&callback),
                    Err(AuthError::InvalidAuthorizationResponse(_))
                ),
                "accepted {target}"
            );
        }
        let valid = Url::parse(&format!(
            "https://app.example:8443/callback?state={}&tenant=one&code=value",
            session.state.as_str()
        ))
        .unwrap();
        session.parse_redirect(&valid).unwrap();
        let mut fragment = valid;
        fragment.set_fragment(Some("unexpected"));
        assert!(matches!(
            session.parse_redirect(&fragment),
            Err(AuthError::InvalidAuthorizationResponse(_))
        ));
        for query in [
            "tenant=1&tenant=1",
            "tenant=%FF",
            "tenant=%",
            "%73tate=fixed",
        ] {
            assert!(matches!(
                AuthorizationRequest::new(
                    service_configuration(),
                    "client",
                    Url::parse(&format!("com.example.app:/callback?{query}")).unwrap(),
                    vec![]
                ),
                Err(AuthError::InvalidInput(_))
            ));
        }
    }

    #[test]
    fn rejects_duplicate_and_conflicting_authorization_parameters() {
        let session = request(&[]).begin().unwrap();
        let state = &session.state;
        let duplicate = Url::parse(&format!(
            "com.example.app:/oauth2redirect?code=one&code=two&state={state}"
        ))
        .unwrap();
        assert!(matches!(
            session.parse_redirect(&duplicate),
            Err(AuthError::InvalidAuthorizationResponse(
                "response contains a duplicate parameter"
            ))
        ));

        let conflict = Url::parse(&format!(
            "com.example.app:/oauth2redirect?code=one&error=denied&state={state}"
        ))
        .unwrap();
        assert!(matches!(
            session.parse_redirect(&conflict),
            Err(AuthError::InvalidAuthorizationResponse(
                "response contains both code and error"
            ))
        ));
    }

    #[test]
    fn additional_parameters_cannot_override_protocol_fields() {
        let result = request(&[]).with_additional_parameter("state", "attacker-controlled");
        assert!(matches!(
            result,
            Err(AuthError::InvalidInput(
                "additional parameter has an empty or reserved name"
            ))
        ));
    }

    #[test]
    fn all_reserved_names_are_rejected_in_builders_and_authorization_endpoint_query() {
        for name in RESERVED_AUTHORIZATION_PARAMETERS
            .iter()
            .copied()
            .chain(std::iter::once(""))
        {
            assert!(matches!(
                request(&[]).with_additional_parameter(name, "override"),
                Err(AuthError::InvalidInput(_))
            ));
            if name.is_empty() {
                continue;
            }
            for encoded in [
                name.to_owned(),
                format!("%{:02X}{}", name.as_bytes()[0], &name[1..]),
            ] {
                let configuration = ServiceConfiguration::new(
                    Url::parse(&format!(
                        "https://issuer.example/authorize?{encoded}=override"
                    ))
                    .unwrap(),
                    Url::parse("https://issuer.example/token").unwrap(),
                )
                .unwrap();
                assert!(matches!(
                    AuthorizationRequest::new(
                        configuration,
                        "client",
                        Url::parse("com.example.app:/callback").unwrap(),
                        vec![]
                    )
                    .unwrap()
                    .begin(),
                    Err(AuthError::InvalidInput(_))
                ));
            }
        }
        for name in RESERVED_TOKEN_PARAMETERS
            .iter()
            .copied()
            .chain(std::iter::once(""))
        {
            assert!(matches!(
                request(&[]).with_additional_token_parameter(name, "override"),
                Err(AuthError::InvalidInput(_))
            ));
        }
        // Names are case-sensitive, and percent signs in caller-supplied names
        // are serialized literally rather than interpreted as escapes.
        let session = request(&[])
            .with_additional_parameter("STATE", "extension")
            .unwrap()
            .with_additional_parameter("st%61te", "literal")
            .unwrap()
            .begin()
            .unwrap();
        let parameters: BTreeMap<_, _> = session
            .authorization_url()
            .query_pairs()
            .into_owned()
            .collect();
        assert_eq!(parameters["state"], session.state.as_str());
        assert_eq!(parameters["STATE"], "extension");
        assert_eq!(parameters["st%61te"], "literal");
    }

    #[test]
    fn additional_token_parameters_cannot_override_protocol_or_client_fields() {
        for name in ["grant_type", "refresh_token", "client_id", "client_secret"] {
            let result = request(&[]).with_additional_token_parameter(name, "caller-value");
            assert!(matches!(
                result,
                Err(AuthError::InvalidInput(
                    "additional token parameter has an empty or reserved name"
                ))
            ));
        }
    }

    #[tokio::test]
    async fn code_exchange_sends_verifier_and_preserves_unknown_token_fields() {
        let session = request(&[])
            .with_additional_token_parameter("audience", "https://api.example")
            .unwrap()
            .begin()
            .unwrap();
        let redirect = Url::parse(&format!(
            "com.example.app:/oauth2redirect?code=auth-code&state={}",
            session.state
        ))
        .unwrap();
        let authorization_response = session.parse_redirect(&redirect).unwrap();
        let transport = test_transport(
            StatusCode::OK,
            br#"{
                "access_token":"access",
                "token_type":"Bearer",
                "expires_in":3600,
                "refresh_token":"refresh",
                "provider_data":{"key":"value"}
            }"#,
        );

        let token_response = session
            .exchange_code(
                &transport,
                &authorization_response,
                CancellationHandle::new(),
            )
            .await
            .unwrap();
        let sent_request = transport.request.lock().unwrap().take().unwrap();
        let form: BTreeMap<_, _> = form_urlencoded::parse(&sent_request.body)
            .into_owned()
            .collect();
        let challenge = session
            .authorization_url()
            .query_pairs()
            .find(|(name, _)| name == "code_challenge")
            .unwrap()
            .1;
        let verifier = form.get("code_verifier").unwrap();

        assert_eq!(sent_request.method, Method::POST);
        assert_eq!(sent_request.url.as_str(), "https://issuer.example/token");
        assert_eq!(
            form.get("grant_type").map(String::as_str),
            Some("authorization_code")
        );
        assert_eq!(form.get("code").map(String::as_str), Some("auth-code"));
        assert_eq!(
            form.get("audience").map(String::as_str),
            Some("https://api.example")
        );
        assert_eq!(
            URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
            challenge
        );
        assert_eq!(token_response.access_token, "access");
        assert_eq!(token_response.id_token, None);
        assert_eq!(
            token_response.additional_parameters["provider_data"]["key"],
            "value"
        );
    }

    #[tokio::test]
    async fn openid_code_exchange_rejects_missing_or_malformed_id_tokens() {
        for (body, expected_error) in [
            (
                br#"{"access_token":"access","token_type":"Bearer"}"#.as_slice(),
                "openid token response is missing an ID Token",
            ),
            (
                br#"{"access_token":"access","token_type":"Bearer","id_token":"not.a.jwt"}"#
                    .as_slice(),
                "JWT header is malformed or unsupported",
            ),
        ] {
            let session = request(&["openid"]).begin().unwrap();
            let redirect = Url::parse(&format!(
                "com.example.app:/oauth2redirect?code=auth-code&state={}",
                session.state
            ))
            .unwrap();
            let authorization_response = session.parse_redirect(&redirect).unwrap();
            let transport = test_transport(StatusCode::OK, body);

            assert!(matches!(
                session
                    .exchange_code(
                        &transport,
                        &authorization_response,
                        CancellationHandle::new(),
                    )
                    .await,
                Err(AuthError::InvalidIdToken(message)) if message == expected_error
            ));
        }
    }

    #[tokio::test]
    async fn openid_code_exchange_applies_the_audience_trust_policy() {
        use crate::id_token::tests::{jwks, ScriptedTransport, TestKey};
        use crate::HttpResponse;
        use serde_json::{json, Value};
        use std::time::{SystemTime, UNIX_EPOCH};

        let key = TestKey::rs256();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let base_claims = json!({
            "iss": "https://issuer.example/",
            "sub": "user-123",
            "aud": "native-client",
            "exp": now + 300,
            "iat": now,
        });
        let jwks_body = serde_json::to_vec(&jwks(&[&key])).unwrap();
        let plain = ServiceConfiguration::new(
            Url::parse("https://issuer.example/authorize").unwrap(),
            Url::parse("https://issuer.example/token").unwrap(),
        )
        .unwrap()
        .with_id_token_validation(
            "https://issuer.example/",
            Url::parse("https://issuer.example/keys").unwrap(),
        )
        .unwrap();
        let trusted = plain
            .clone()
            .with_trusted_audiences(["https://additional.example"])
            .unwrap();

        // Begins the session, signs a token for its nonce, and exchanges the
        // code against the queued token and JWKS responses.
        async fn exchange(
            configuration: &ServiceConfiguration,
            aud: Value,
            base_claims: &Value,
            key: &TestKey,
            jwks_body: &[u8],
        ) -> Result<TokenResponse> {
            let session = AuthorizationRequest::new(
                configuration.clone(),
                "native-client",
                Url::parse("com.example.app:/oauth2redirect").unwrap(),
                vec!["openid".to_owned()],
            )
            .unwrap()
            .begin()
            .unwrap();
            let mut claims = base_claims.clone();
            claims["aud"] = aud;
            claims["nonce"] = json!(session.nonce().unwrap());
            let id_token = key.sign(claims);
            let response_body = serde_json::to_vec(&json!({
                "access_token": "access",
                "token_type": "Bearer",
                "id_token": id_token,
            }))
            .unwrap();
            let redirect = Url::parse(&format!(
                "com.example.app:/oauth2redirect?code=auth-code&state={}",
                session.state
            ))
            .unwrap();
            let response = session.parse_redirect(&redirect).unwrap();
            let responses = vec![
                Ok(HttpResponse {
                    status: StatusCode::OK,
                    headers: http::HeaderMap::new(),
                    body: response_body,
                }),
                Ok(HttpResponse {
                    status: StatusCode::OK,
                    headers: http::HeaderMap::new(),
                    body: jwks_body.to_vec(),
                }),
            ];
            let transport = ScriptedTransport::new(responses, false);
            session
                .exchange_code(&transport, &response, CancellationHandle::new())
                .await
        }

        let single = json!("native-client");
        let additional = json!(["native-client", "https://additional.example"]);

        // A token whose only audience is the client ID is accepted under the
        // default (empty) trust list, as before.
        exchange(&plain, single, &base_claims, &key, &jwks_body)
            .await
            .unwrap();

        // With the default trust list the additional audience is rejected.
        assert!(matches!(
            exchange(&plain, additional.clone(), &base_claims, &key, &jwks_body).await,
            Err(AuthError::InvalidIdToken(
                "ID Token contains an untrusted audience"
            ))
        ));

        // Listing the audience trusts it.
        exchange(&trusted, additional, &base_claims, &key, &jwks_body)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn code_exchange_checks_auth_time_against_max_age() {
        use crate::id_token::tests::{jwks, ScriptedTransport, TestKey};
        use crate::HttpResponse;
        use serde_json::json;
        use std::time::{SystemTime, UNIX_EPOCH};

        let key = TestKey::rs256();
        let configuration = ServiceConfiguration::new(
            Url::parse("https://issuer.example/authorize").unwrap(),
            Url::parse("https://issuer.example/token").unwrap(),
        )
        .unwrap()
        .with_id_token_validation(
            "https://issuer.example/",
            Url::parse("https://issuer.example/keys").unwrap(),
        )
        .unwrap();

        // Signs a token for the session's nonce with the given `auth_time`
        // claim, and exchanges the code against the queued responses.
        async fn exchange(
            configuration: &ServiceConfiguration,
            max_age: Option<u64>,
            auth_time: Option<u64>,
            key: &TestKey,
        ) -> Result<TokenResponse> {
            let mut builder = AuthorizationRequest::new(
                configuration.clone(),
                "native-client",
                Url::parse("com.example.app:/oauth2redirect").unwrap(),
                vec!["openid".to_owned()],
            )
            .unwrap();
            if let Some(max_age) = max_age {
                builder = builder.with_max_age(max_age);
            }
            let session = builder.begin().unwrap();
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let mut claims = json!({
                "iss": "https://issuer.example/",
                "sub": "user-123",
                "aud": "native-client",
                "exp": now + 300,
                "iat": now,
                "nonce": session.nonce().unwrap(),
            });
            match auth_time {
                Some(auth_time) => claims["auth_time"] = json!(auth_time),
                None => {
                    claims.as_object_mut().unwrap().remove("auth_time");
                }
            }
            let id_token = key.sign(claims);
            let response_body = serde_json::to_vec(&json!({
                "access_token": "access",
                "token_type": "Bearer",
                "id_token": id_token,
            }))
            .unwrap();
            let redirect = Url::parse(&format!(
                "com.example.app:/oauth2redirect?code=auth-code&state={}",
                session.state
            ))
            .unwrap();
            let response = session.parse_redirect(&redirect).unwrap();
            let responses = vec![
                Ok(HttpResponse {
                    status: StatusCode::OK,
                    headers: http::HeaderMap::new(),
                    body: response_body,
                }),
                Ok(HttpResponse {
                    status: StatusCode::OK,
                    headers: http::HeaderMap::new(),
                    body: serde_json::to_vec(&jwks(&[key])).unwrap(),
                }),
            ];
            let transport = ScriptedTransport::new(responses, false);
            session
                .exchange_code(&transport, &response, CancellationHandle::new())
                .await
        }

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();

        // Without max_age, an old auth_time is irrelevant and the exchange
        // keeps its previous behavior.
        exchange(&configuration, None, Some(now - 10_000), &key)
            .await
            .unwrap();

        // Setting max_age rejects the response when the ID Token has no
        // auth_time claim.
        assert!(matches!(
            exchange(&configuration, Some(300), None, &key).await,
            Err(AuthError::InvalidIdToken(
                "ID Token is missing the auth_time claim"
            ))
        ));

        // An auth_time within max_age plus the leeway is accepted.
        exchange(&configuration, Some(300), Some(now), &key)
            .await
            .unwrap();

        // These exchanges read the real clock, which keeps moving while each
        // one signs and validates a token, so they stay well away from the
        // window's edge. The exact one-second boundary is covered with a fixed
        // clock in id_token's
        // auth_time_within_max_age_allows_exactly_the_clock_skew_leeway.
        exchange(&configuration, Some(300), Some(now - 300), &key)
            .await
            .unwrap();
        assert!(matches!(
            exchange(&configuration, Some(300), Some(now - 1_000), &key).await,
            Err(AuthError::InvalidIdToken("ID Token's auth_time is too old"))
        ));

        // max_age = 0 rejects an auth_time well beyond the leeway, and accepts
        // a current one.
        assert!(matches!(
            exchange(&configuration, Some(0), Some(now - 1_000), &key).await,
            Err(AuthError::InvalidIdToken("ID Token's auth_time is too old"))
        ));
        exchange(&configuration, Some(0), Some(now), &key)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn code_exchange_rejects_max_age_without_an_id_token() {
        // A non-openid request has no nonce and no ID Token in the response,
        // so a requested max_age cannot be satisfied.
        use crate::HttpResponse;
        let session = request(&[]).with_max_age(60).begin().unwrap();
        let response_body = serde_json::to_vec(
            &serde_json::json!({"access_token": "access", "token_type": "Bearer"}),
        )
        .unwrap();
        let redirect = Url::parse(&format!(
            "com.example.app:/oauth2redirect?code=auth-code&state={}",
            session.state
        ))
        .unwrap();
        let response = session.parse_redirect(&redirect).unwrap();
        let transport = crate::id_token::tests::ScriptedTransport::new(
            vec![Ok(HttpResponse {
                status: StatusCode::OK,
                headers: http::HeaderMap::new(),
                body: response_body,
            })],
            false,
        );
        assert!(matches!(
            session
                .exchange_code(&transport, &response, CancellationHandle::new())
                .await,
            Err(AuthError::InvalidIdToken(
                "max_age was requested but the token response has no ID Token"
            ))
        ));
    }

    #[test]
    fn authorization_request_sends_max_age_in_the_query() {
        let session = request(&["openid"]).with_max_age(60).begin().unwrap();
        let parameters: BTreeMap<_, _> = session
            .authorization_url()
            .query_pairs()
            .into_owned()
            .collect();
        assert_eq!(parameters["max_age"], "60");

        // Without the option, the parameter is absent and the rest of the
        // request is unchanged.
        let session = request(&["openid"]).begin().unwrap();
        let parameters: BTreeMap<_, _> = session
            .authorization_url()
            .query_pairs()
            .into_owned()
            .collect();
        assert!(!parameters.contains_key("max_age"));
    }

    #[tokio::test]
    async fn code_exchange_surfaces_oauth_errors() {
        let session = request(&[]).begin().unwrap();
        let redirect = Url::parse(&format!(
            "com.example.app:/oauth2redirect?code=auth-code&state={}",
            session.state
        ))
        .unwrap();
        let authorization_response = session.parse_redirect(&redirect).unwrap();
        let transport = test_transport(
            StatusCode::BAD_REQUEST,
            br#"{"error":"invalid_grant","error_description":"expired code"}"#,
        );

        assert!(matches!(
            session
                .exchange_code(
                    &transport,
                    &authorization_response,
                    CancellationHandle::new()
                )
                .await,
            Err(AuthError::AuthorizationServer { code, .. }) if code == "invalid_grant"
        ));
    }

    #[tokio::test]
    async fn code_exchange_rejects_response_from_another_session() {
        let first_session = request(&[]).begin().unwrap();
        let second_session = request(&[]).begin().unwrap();
        let redirect = Url::parse(&format!(
            "com.example.app:/oauth2redirect?code=auth-code&state={}",
            first_session.state
        ))
        .unwrap();
        let authorization_response = first_session.parse_redirect(&redirect).unwrap();
        let transport = test_transport(
            StatusCode::OK,
            br#"{"access_token":"access","token_type":"Bearer"}"#,
        );

        assert!(matches!(
            second_session
                .exchange_code(
                    &transport,
                    &authorization_response,
                    CancellationHandle::new()
                )
                .await,
            Err(AuthError::InvalidAuthorizationResponse(
                "authorization response belongs to a different session"
            ))
        ));
        assert!(transport.request.lock().unwrap().is_none());
    }
}
