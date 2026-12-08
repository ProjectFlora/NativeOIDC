use std::collections::BTreeSet;

use url::Url;

use super::validation::{
    parse_issuer, validate_end_session_endpoint, validate_endpoint, validate_jwks_endpoint,
    validate_registration_endpoint, validate_revocation_endpoint,
};
use crate::{id_token::JwksCache, AuthError, Result};

#[derive(Clone)]
/// Authorization, token, OIDC, registration, and end-session endpoint configuration.
pub struct ServiceConfiguration {
    pub(super) authorization_endpoint: Url,
    pub(super) token_endpoint: Url,
    pub(super) revocation_endpoint: Option<Url>,
    pub(super) end_session_endpoint: Option<Url>,
    pub(super) registration_endpoint: Option<Url>,
    pub(super) issuer: Option<String>,
    pub(super) jwks_uri: Option<Url>,
    pub(super) jwks_cache: JwksCache,
    /// Additional ID Token audiences the host trusts, beyond the client ID
    /// itself. Empty by default, which rejects every additional audience
    /// (OpenID Connect Core 3.1.3.7).
    pub(super) trusted_audiences: BTreeSet<String>,
    /// Whether the authorization server provides the `iss` parameter in
    /// authorization responses (RFC 9207), so that a response without it is
    /// rejected. Read from the discovery metadata
    /// (`authorization_response_iss_parameter_supported`), or turned on by
    /// the host with
    /// [`with_authorization_response_iss_required`](Self::with_authorization_response_iss_required).
    pub(super) authorization_response_iss_parameter_supported: bool,
}

impl ServiceConfiguration {
    /// Creates a configuration from explicit authorization and token endpoints.
    pub fn new(authorization_endpoint: Url, token_endpoint: Url) -> Result<Self> {
        validate_endpoint(&authorization_endpoint)?;
        validate_endpoint(&token_endpoint)?;

        Ok(Self {
            authorization_endpoint,
            token_endpoint,
            revocation_endpoint: None,
            end_session_endpoint: None,
            registration_endpoint: None,
            issuer: None,
            jwks_uri: None,
            jwks_cache: JwksCache::default(),
            trusted_audiences: BTreeSet::new(),
            authorization_response_iss_parameter_supported: false,
        })
    }

    /// Adds an OAuth 2.0 token revocation endpoint. It must use HTTPS, or HTTP
    /// on a loopback host (`127.0.0.0/8`, `::1`, or `localhost`).
    pub fn with_revocation_endpoint(mut self, endpoint: Url) -> Result<Self> {
        validate_revocation_endpoint(&endpoint)?;
        self.revocation_endpoint = Some(endpoint);
        Ok(self)
    }

    /// Adds an HTTPS end-session endpoint.
    pub fn with_end_session_endpoint(mut self, endpoint: Url) -> Result<Self> {
        validate_end_session_endpoint(&endpoint)?;
        self.end_session_endpoint = Some(endpoint);
        Ok(self)
    }

    /// Adds an HTTPS dynamic client registration endpoint.
    pub fn with_registration_endpoint(mut self, endpoint: Url) -> Result<Self> {
        validate_registration_endpoint(&endpoint)?;
        self.registration_endpoint = Some(endpoint);
        Ok(self)
    }

    /// Configures the issuer and JWKS endpoint used to validate ID Tokens.
    ///
    /// The issuer identifier is kept exactly as given and compared with the ID
    /// Token `iss` claim by simple string comparison, as OpenID Connect Core
    /// requires. No trailing slash is added or removed, so
    /// `https://issuer.example` and `https://issuer.example/` are different
    /// issuers. Passing a [`Url`] uses its serialization, which always has a
    /// path; pass a string for an issuer without a path. The issuer must be an
    /// HTTPS URL without user info, query, fragment, whitespace, or control
    /// characters.
    pub fn with_id_token_validation(
        mut self,
        issuer: impl AsRef<str>,
        jwks_uri: Url,
    ) -> Result<Self> {
        let issuer = issuer.as_ref();
        parse_issuer(issuer)?;
        validate_jwks_endpoint(&jwks_uri)?;
        self.issuer = Some(issuer.to_owned());
        self.jwks_uri = Some(jwks_uri);
        self.jwks_cache = JwksCache::default();
        Ok(self)
    }

    /// Configures the additional audiences the host trusts in ID Tokens.
    ///
    /// The `aud` claim of a validated ID Token must contain the client ID;
    /// every other value must be in this list, or the token is rejected
    /// (OpenID Connect Core 1.0 section 3.1.3.7). The list is empty by
    /// default, which rejects every additional audience. The client ID
    /// itself is always trusted and should not be listed.
    ///
    /// Values are compared with the claim exactly as given, case-sensitively,
    /// and must not be empty or whitespace-only. Duplicates are ignored, and
    /// calling this method again replaces the previously configured list.
    pub fn with_trusted_audiences<A, I>(mut self, audiences: I) -> Result<Self>
    where
        A: AsRef<str>,
        I: IntoIterator<Item = A>,
    {
        let mut trusted_audiences = BTreeSet::new();
        for audience in audiences {
            let audience = audience.as_ref();
            if audience.trim().is_empty() {
                return Err(AuthError::InvalidInput(
                    "trusted audiences must not be empty or whitespace-only",
                ));
            }
            trusted_audiences.insert(audience.to_owned());
        }
        self.trusted_audiences = trusted_audiences;
        Ok(self)
    }

    /// Requires the `iss` parameter in authorization responses (RFC 9207).
    ///
    /// Use this with explicitly configured endpoints when the authorization
    /// server always sends `iss`, which RFC 9207 section 2.4 lets clients
    /// know from a static configuration instead of discovery metadata. A
    /// callback without `iss` is then rejected, and an `iss` that does not
    /// exactly equal the configured issuer is rejected as before. This is the
    /// defense against mix-up attacks (RFC 9700 section 4.4) when the client
    /// talks to more than one authorization server.
    ///
    /// The requirement needs an issuer to compare `iss` with: configure one
    /// with [`with_id_token_validation`](Self::with_id_token_validation),
    /// before or after this call, or [`AuthorizationRequest::new`] rejects
    /// the configuration. A discovered configuration already requires `iss`
    /// when its metadata says the server supports the parameter. The
    /// requirement cannot be turned off once set.
    ///
    /// [`AuthorizationRequest::new`]: crate::AuthorizationRequest::new
    pub fn with_authorization_response_iss_required(mut self) -> Self {
        self.authorization_response_iss_parameter_supported = true;
        self
    }

    /// Returns the configured authorization endpoint.
    pub fn authorization_endpoint(&self) -> &Url {
        &self.authorization_endpoint
    }

    /// Returns the configured token endpoint.
    pub fn token_endpoint(&self) -> &Url {
        &self.token_endpoint
    }

    /// Returns the configured token revocation endpoint, if any.
    pub fn revocation_endpoint(&self) -> Option<&Url> {
        self.revocation_endpoint.as_ref()
    }

    /// Returns the configured end-session endpoint, if any.
    pub fn end_session_endpoint(&self) -> Option<&Url> {
        self.end_session_endpoint.as_ref()
    }

    /// Returns the configured client registration endpoint, if any.
    pub fn registration_endpoint(&self) -> Option<&Url> {
        self.registration_endpoint.as_ref()
    }

    /// Returns the configured OIDC issuer identifier, if any, exactly as it is
    /// compared with the ID Token `iss` claim.
    pub fn issuer(&self) -> Option<&str> {
        self.issuer.as_deref()
    }

    /// Returns the configured JWKS endpoint, if any.
    pub fn jwks_uri(&self) -> Option<&Url> {
        self.jwks_uri.as_ref()
    }

    /// Returns the additional audiences the host trusts in ID Tokens, as
    /// configured with [`with_trusted_audiences`](Self::with_trusted_audiences).
    pub fn trusted_audiences(&self) -> &BTreeSet<String> {
        &self.trusted_audiences
    }

    /// Returns whether authorization responses must contain the `iss`
    /// parameter (RFC 9207): `true` when the discovery metadata says the
    /// authorization server supports it, or after
    /// [`with_authorization_response_iss_required`](Self::with_authorization_response_iss_required).
    pub fn authorization_response_iss_required(&self) -> bool {
        self.authorization_response_iss_parameter_supported
    }
}

#[cfg(test)]
mod tests {
    use super::ServiceConfiguration;
    use crate::AuthError;
    use std::collections::BTreeSet;
    use url::Url;

    fn configuration() -> ServiceConfiguration {
        ServiceConfiguration::new(
            Url::parse("https://issuer.example/authorize").unwrap(),
            Url::parse("https://issuer.example/token").unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn authorization_response_iss_is_not_required_by_default() {
        assert!(!configuration().authorization_response_iss_required());
    }

    #[test]
    fn with_authorization_response_iss_required_survives_later_builder_calls() {
        let configuration = configuration().with_authorization_response_iss_required();
        assert!(configuration.authorization_response_iss_required());

        let configuration = configuration
            .with_id_token_validation(
                "https://issuer.example/",
                Url::parse("https://issuer.example/keys").unwrap(),
            )
            .unwrap()
            .with_trusted_audiences(["https://trusted.example"])
            .unwrap();
        assert!(configuration.authorization_response_iss_required());
    }

    #[test]
    fn trusted_audiences_default_to_empty() {
        assert!(configuration().trusted_audiences().is_empty());
    }

    #[test]
    fn with_trusted_audiences_rejects_empty_and_whitespace_only_values() {
        for value in ["", "  ", "\t", "\n"] {
            let result = configuration().with_trusted_audiences([value]);
            assert!(
                matches!(result, Err(AuthError::InvalidInput(_))),
                "{value:?} must be rejected"
            );
        }
    }

    #[test]
    fn with_trusted_audiences_keeps_values_exactly_and_deduplicates() {
        let configuration = configuration()
            .with_trusted_audiences([
                "https://trusted.example",
                "https://trusted.example",
                "native-client",
            ])
            .unwrap();
        assert_eq!(
            configuration.trusted_audiences(),
            &BTreeSet::from([
                "https://trusted.example".to_owned(),
                "native-client".to_owned(),
            ])
        );
    }

    #[test]
    fn with_trusted_audiences_accepts_slices_and_owned_strings() {
        let configuration = configuration()
            .with_trusted_audiences(["https://trusted.example", "first"])
            .unwrap();
        assert_eq!(
            configuration.trusted_audiences(),
            &BTreeSet::from(["first".to_owned(), "https://trusted.example".to_owned(),])
        );

        let configuration = configuration
            .with_trusted_audiences(vec!["https://other.example".to_owned(), "first".to_owned()])
            .unwrap();
        assert_eq!(
            configuration.trusted_audiences(),
            &BTreeSet::from(["first".to_owned(), "https://other.example".to_owned(),])
        );

        // A later call replaces the earlier list.
        let configuration = configuration
            .with_trusted_audiences(["https://again.example"])
            .unwrap();
        assert_eq!(
            configuration.trusted_audiences(),
            &BTreeSet::from(["https://again.example".to_owned()])
        );
    }
}
