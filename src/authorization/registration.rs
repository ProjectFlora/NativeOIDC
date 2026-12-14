use std::collections::HashSet;

use http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use serde::Serialize;
use serde_json::Value;
use url::Url;

use super::{
    json::UniqueJsonObject,
    validation::{parse_oauth_error_fields, validate_bearer_token, validate_redirect_uri},
    ServiceConfiguration,
};
use crate::{AuthError, CancellationHandle, HttpRequest, HttpTransport, Result};

/// A dynamic client registration request for a native public client.
pub struct ClientRegistrationRequest {
    registration_endpoint: Url,
    redirect_uris: Vec<Url>,
    client_name: Option<String>,
    initial_access_token: Option<String>,
}

impl ClientRegistrationRequest {
    /// Creates a request using the configured registration endpoint.
    ///
    /// At least one unique redirect URI is required.
    pub fn new(configuration: &ServiceConfiguration, redirect_uris: Vec<Url>) -> Result<Self> {
        let registration_endpoint =
            configuration
                .registration_endpoint
                .clone()
                .ok_or(AuthError::InvalidInput(
                    "client registration endpoint is not configured",
                ))?;
        if redirect_uris.is_empty() {
            return Err(AuthError::InvalidInput(
                "client registration requires at least one redirect URI",
            ));
        }

        let mut unique_redirect_uris = HashSet::new();
        for redirect_uri in &redirect_uris {
            validate_redirect_uri(redirect_uri)?;
            if !unique_redirect_uris.insert(redirect_uri.as_str()) {
                return Err(AuthError::InvalidInput(
                    "client registration contains a duplicate redirect URI",
                ));
            }
        }

        Ok(Self {
            registration_endpoint,
            redirect_uris,
            client_name: None,
            initial_access_token: None,
        })
    }

    /// Sets the optional display name sent to the registration endpoint.
    pub fn with_client_name(mut self, client_name: impl Into<String>) -> Result<Self> {
        let client_name = client_name.into();
        if client_name.trim().is_empty() {
            return Err(AuthError::InvalidInput("client name must not be empty"));
        }
        self.client_name = Some(client_name);
        Ok(self)
    }

    /// Sets a per-request bearer token for a protected registration endpoint.
    pub fn with_initial_access_token(
        mut self,
        initial_access_token: impl Into<String>,
    ) -> Result<Self> {
        let initial_access_token = initial_access_token.into();
        validate_bearer_token(&initial_access_token)?;
        self.initial_access_token = Some(initial_access_token);
        Ok(self)
    }

    /// Registers the public client and returns its client ID.
    pub async fn register(
        self,
        transport: &dyn HttpTransport,
        cancellation: CancellationHandle,
    ) -> Result<ClientRegistrationResponse> {
        let metadata = ClientRegistrationMetadata {
            application_type: "native",
            redirect_uris: self.redirect_uris.iter().map(Url::as_str).collect(),
            response_types: ["code"],
            grant_types: ["authorization_code", "refresh_token"],
            token_endpoint_auth_method: "none",
            client_name: self.client_name.as_deref(),
        };
        let body = serde_json::to_vec(&metadata)
            .map_err(|_| AuthError::InvalidInput("registration metadata is invalid"))?;

        let mut headers = HeaderMap::new();
        headers.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        if let Some(initial_access_token) = &self.initial_access_token {
            let mut authorization =
                HeaderValue::from_str(&format!("Bearer {initial_access_token}")).map_err(|_| {
                    AuthError::InvalidInput("initial access token is not a valid bearer token")
                })?;
            authorization.set_sensitive(true);
            headers.insert(header::AUTHORIZATION, authorization);
        }

        let request = HttpRequest {
            method: Method::POST,
            url: self.registration_endpoint,
            headers,
            body,
        };
        let response = tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(AuthError::Cancelled),
            response = transport.execute(request, cancellation.clone()) => response,
        }?;
        if !response.status.is_success() {
            // Parse an OAuth error body only for 400 and 401, as the token,
            // refresh, and revocation paths do. Any other non-2xx status, notably
            // 429 and 503 from a proxy or gateway, keeps its status even when its
            // body resembles an OAuth error, so a transient server error is not
            // mistaken for a permanent client error.
            if matches!(
                response.status,
                StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED
            ) {
                if let Some(error) = parse_registration_error(&response.body) {
                    return Err(error);
                }
            }
            return Err(AuthError::HttpStatus(response.status));
        }

        parse_client_registration_response(&response.body)
    }
}

/// Parses a registration error body and returns it as
/// [`AuthError::ClientRegistrationServer`].
///
/// RFC 7591 section 3.2.2 uses the same `error` and `error_description`
/// fields as OAuth error responses, so the body is parsed by the shared
/// helper: a non-empty code plus string-typed optional fields limited to the
/// RFC 6749 character set. A body that fails the rules is unusable, so
/// `None` is returned and the caller reports the HTTP status instead of the
/// provider text. A body with duplicate member names is unusable, as on the
/// token surface.
fn parse_registration_error(body: &[u8]) -> Option<AuthError> {
    let UniqueJsonObject(value) = serde_json::from_slice(body).ok()?;
    let fields = parse_oauth_error_fields(|name| {
        value
            .get(name)
            .map(|value| value.as_str().map(str::to_owned))
    })?;
    Some(AuthError::ClientRegistrationServer {
        code: fields.code,
        description: fields.description,
    })
}

#[derive(Serialize)]
struct ClientRegistrationMetadata<'a> {
    application_type: &'static str,
    redirect_uris: Vec<&'a str>,
    response_types: [&'static str; 1],
    grant_types: [&'static str; 2],
    token_endpoint_auth_method: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_name: Option<&'a str>,
}

/// The client identifier returned by dynamic registration.
pub struct ClientRegistrationResponse {
    client_id: String,
}

impl ClientRegistrationResponse {
    /// Returns the registered public client ID.
    pub fn client_id(&self) -> &str {
        &self.client_id
    }
}

fn parse_client_registration_response(body: &[u8]) -> Result<ClientRegistrationResponse> {
    let UniqueJsonObject(mut object) = serde_json::from_slice(body).map_err(|_| {
        AuthError::InvalidClientRegistrationResponse(
            "response is not a JSON object with unique member names",
        )
    })?;
    if object.contains_key("client_secret") {
        return Err(AuthError::InvalidClientRegistrationResponse(
            "public client registration response must not include a client_secret",
        ));
    }
    if object.get("application_type").and_then(Value::as_str) != Some("native") {
        return Err(AuthError::InvalidClientRegistrationResponse(
            "application_type is not native",
        ));
    }
    if object
        .get("token_endpoint_auth_method")
        .and_then(Value::as_str)
        != Some("none")
    {
        return Err(AuthError::InvalidClientRegistrationResponse(
            "token endpoint authentication method is not none",
        ));
    }

    let client_id = object
        .remove("client_id")
        .and_then(|value| value.as_str().map(str::to_owned))
        .filter(|client_id| !client_id.trim().is_empty())
        .ok_or(AuthError::InvalidClientRegistrationResponse(
            "client_id is missing or invalid",
        ))?;
    Ok(ClientRegistrationResponse { client_id })
}

#[cfg(test)]
mod tests {
    use http::StatusCode;

    use super::*;
    use crate::authorization::test_support::*;

    #[tokio::test]
    async fn client_registration_sends_public_native_metadata() {
        let configuration = service_configuration()
            .with_registration_endpoint(Url::parse("https://issuer.example/register").unwrap())
            .unwrap();
        let redirect_uri = Url::parse("com.example.app:/oauth2redirect").unwrap();
        let transport = test_transport(
            StatusCode::CREATED,
            br#"{
                "client_id":"registered-client",
                "application_type":"native",
                "token_endpoint_auth_method":"none"
            }"#,
        );
        let response = ClientRegistrationRequest::new(&configuration, vec![redirect_uri.clone()])
            .unwrap()
            .with_client_name("Example App")
            .unwrap()
            .with_initial_access_token("registration-token")
            .unwrap()
            .register(&transport, CancellationHandle::new())
            .await
            .unwrap();

        assert_eq!(response.client_id(), "registered-client");
        let request = transport.request.lock().unwrap().take().unwrap();
        assert_eq!(request.method, Method::POST);
        assert_eq!(request.url.as_str(), "https://issuer.example/register");
        assert_eq!(
            request.headers.get(header::CONTENT_TYPE).unwrap(),
            "application/json"
        );
        let authorization = request.headers.get(header::AUTHORIZATION).unwrap();
        assert_eq!(authorization, "Bearer registration-token");
        assert!(authorization.is_sensitive());

        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["application_type"], "native");
        assert_eq!(body["client_name"], "Example App");
        assert_eq!(
            body["grant_types"],
            serde_json::json!(["authorization_code", "refresh_token"])
        );
        assert_eq!(
            body["redirect_uris"],
            serde_json::json!([redirect_uri.as_str()])
        );
        assert_eq!(body["response_types"], serde_json::json!(["code"]));
        assert_eq!(body["token_endpoint_auth_method"], "none");
        assert!(body.get("client_secret").is_none());
    }

    #[tokio::test]
    async fn client_registration_rejects_responses_that_are_not_public_clients() {
        let configuration = service_configuration()
            .with_registration_endpoint(Url::parse("https://issuer.example/register").unwrap())
            .unwrap();
        let request = || {
            ClientRegistrationRequest::new(
                &configuration,
                vec![Url::parse("com.example.app:/oauth2redirect").unwrap()],
            )
            .unwrap()
        };

        let with_client_secret = test_transport(
            StatusCode::CREATED,
            br#"{
                "client_id":"registered-client",
                "client_secret":"must-not-be-used",
                "application_type":"native",
                "token_endpoint_auth_method":"none"
            }"#,
        );
        assert!(matches!(
            request()
                .register(&with_client_secret, CancellationHandle::new())
                .await,
            Err(AuthError::InvalidClientRegistrationResponse(
                "public client registration response must not include a client_secret"
            ))
        ));

        let wrong_auth_method = test_transport(
            StatusCode::CREATED,
            br#"{
                "client_id":"registered-client",
                "application_type":"native",
                "token_endpoint_auth_method":"client_secret_basic"
            }"#,
        );
        assert!(matches!(
            request()
                .register(&wrong_auth_method, CancellationHandle::new())
                .await,
            Err(AuthError::InvalidClientRegistrationResponse(
                "token endpoint authentication method is not none"
            ))
        ));
    }

    #[tokio::test]
    async fn client_registration_rejects_duplicate_member_names() {
        let configuration = service_configuration()
            .with_registration_endpoint(Url::parse("https://issuer.example/register").unwrap())
            .unwrap();
        let request = || {
            ClientRegistrationRequest::new(
                &configuration,
                vec![Url::parse("com.example.app:/oauth2redirect").unwrap()],
            )
            .unwrap()
        };
        // A duplicate member name makes the body unusable on both surfaces, as
        // on the token response: the last value is never picked silently.
        let duplicated_success = test_transport(
            StatusCode::CREATED,
            br#"{
                "client_id":"a",
                "client_id":"b",
                "application_type":"web",
                "application_type":"native",
                "token_endpoint_auth_method":"none"
            }"#,
        );
        assert!(matches!(
            request()
                .register(&duplicated_success, CancellationHandle::new())
                .await,
            Err(AuthError::InvalidClientRegistrationResponse(
                "response is not a JSON object with unique member names"
            ))
        ));

        let duplicated_client_id = test_transport(
            StatusCode::CREATED,
            br#"{
                "client_id":"a",
                "client_id":"b",
                "application_type":"native",
                "token_endpoint_auth_method":"none"
            }"#,
        );
        assert!(matches!(
            request()
                .register(&duplicated_client_id, CancellationHandle::new())
                .await,
            Err(AuthError::InvalidClientRegistrationResponse(
                "response is not a JSON object with unique member names"
            ))
        ));
    }

    #[tokio::test]
    async fn client_registration_treats_duplicate_error_members_as_unusable() {
        let configuration = service_configuration()
            .with_registration_endpoint(Url::parse("https://issuer.example/register").unwrap())
            .unwrap();
        let request = || {
            ClientRegistrationRequest::new(
                &configuration,
                vec![Url::parse("com.example.app:/oauth2redirect").unwrap()],
            )
            .unwrap()
        };
        // Like the token surface, an error body with a duplicate member name
        // is unusable, so the endpoint reports the HTTP status instead of
        // either provider value.
        let bodies = [
            br#"{"error":"invalid_redirect_uri","error":"invalid_client_metadata"}"#.as_slice(),
            br#"{"error":"access_denied","error_description":"first","error_description":"second"}"#,
            br#"{"error":"access_denied","error":"access_denied"}"#,
        ];
        for body in bodies {
            let transport = test_transport(StatusCode::BAD_REQUEST, body);
            let result = request()
                .register(&transport, CancellationHandle::new())
                .await;
            assert!(
                matches!(result, Err(AuthError::HttpStatus(StatusCode::BAD_REQUEST))),
                "accepted {body:?}"
            );
        }
    }

    #[tokio::test]
    async fn client_registration_surfaces_server_errors() {
        let configuration = service_configuration()
            .with_registration_endpoint(Url::parse("https://issuer.example/register").unwrap())
            .unwrap();
        let transport = test_transport(
            StatusCode::BAD_REQUEST,
            br#"{
                "error":"invalid_redirect_uri",
                "error_description":"redirect URI is not allowed"
            }"#,
        );
        let result = ClientRegistrationRequest::new(
            &configuration,
            vec![Url::parse("com.example.app:/oauth2redirect").unwrap()],
        )
        .unwrap()
        .register(&transport, CancellationHandle::new())
        .await;

        let request = transport.request.lock().unwrap().take().unwrap();
        assert!(request.headers.get(header::AUTHORIZATION).is_none());
        assert!(matches!(
            result,
            Err(AuthError::ClientRegistrationServer {
                code,
                description: Some(description),
            }) if code == "invalid_redirect_uri" && description == "redirect URI is not allowed"
        ));
    }

    #[tokio::test]
    async fn client_registration_error_text_is_limited_to_the_rfc_6749_character_set() {
        let configuration = service_configuration()
            .with_registration_endpoint(Url::parse("https://issuer.example/register").unwrap())
            .unwrap();
        let request = || {
            ClientRegistrationRequest::new(
                &configuration,
                vec![Url::parse("com.example.app:/oauth2redirect").unwrap()],
            )
            .unwrap()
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
                let transport = test_transport(StatusCode::BAD_REQUEST, body.as_bytes());
                let result = request()
                    .register(&transport, CancellationHandle::new())
                    .await;
                assert!(
                    matches!(result, Err(AuthError::HttpStatus(StatusCode::BAD_REQUEST))),
                    "{field}={value} must be rejected"
                );
            }
        }
    }

    #[tokio::test]
    async fn client_registration_error_bodies_are_unusable_unless_the_field_is_a_string() {
        let configuration = service_configuration()
            .with_registration_endpoint(Url::parse("https://issuer.example/register").unwrap())
            .unwrap();
        // Like the token and callback surfaces, a body is unusable when its
        // code is absent, empty, or of the wrong JSON type, or when
        // `error_description` or `error_uri` is present but not a string:
        // the registration endpoint reports the HTTP status instead of the
        // provider text.
        let malformed = [
            "{}",
            r#"{"error":null}"#,
            r#"{"error":""}"#,
            r#"{"error":1}"#,
            r#"{"error":{}}"#,
            r#"{"error":[]}"#,
            r#"{"error":true}"#,
            r#"{"error":"access_denied","error_description":null}"#,
            r#"{"error":"access_denied","error_description":1}"#,
            r#"{"error":"access_denied","error_description":{}}"#,
            r#"{"error":"access_denied","error_description":[]}"#,
            r#"{"error":"access_denied","error_uri":null}"#,
            r#"{"error":"access_denied","error_uri":1}"#,
            r#"{"error":"access_denied","error_uri":{}}"#,
            r#"{"error":"access_denied","error_uri":true}"#,
        ];
        for body in malformed {
            let transport = test_transport(StatusCode::BAD_REQUEST, body.as_bytes());
            let result = ClientRegistrationRequest::new(
                &configuration,
                vec![Url::parse("com.example.app:/oauth2redirect").unwrap()],
            )
            .unwrap()
            .register(&transport, CancellationHandle::new())
            .await;
            assert!(
                matches!(result, Err(AuthError::HttpStatus(StatusCode::BAD_REQUEST))),
                "accepted {body}"
            );
        }

        // The JSON types a body may use for the error fields, as measured by
        // the token and callback surfaces, are shared here.
        let valid = r#"{"error":"invalid_client_metadata","error_description":"request rejected","error_uri":"https://issuer.example/help"}"#;
        let transport = test_transport(StatusCode::BAD_REQUEST, valid.as_bytes());
        let result = ClientRegistrationRequest::new(
            &configuration,
            vec![Url::parse("com.example.app:/oauth2redirect").unwrap()],
        )
        .unwrap()
        .register(&transport, CancellationHandle::new())
        .await;
        assert!(matches!(
            result,
            Err(AuthError::ClientRegistrationServer {
                code,
                description: Some(description),
            }) if code == "invalid_client_metadata" && description == "request rejected"
        ));
    }

    #[tokio::test]
    async fn client_registration_error_parsing_depends_on_the_status() {
        let configuration = service_configuration()
            .with_registration_endpoint(Url::parse("https://issuer.example/register").unwrap())
            .unwrap();
        let request = || {
            ClientRegistrationRequest::new(
                &configuration,
                vec![Url::parse("com.example.app:/oauth2redirect").unwrap()],
            )
            .unwrap()
        };
        // 400 and 401 parse the body as an OAuth error, as the token path does.
        for status in [StatusCode::BAD_REQUEST, StatusCode::UNAUTHORIZED] {
            let transport = test_transport(
                status,
                br#"{"error":"invalid_client_metadata","error_description":"request rejected"}"#,
            );
            let result = request()
                .register(&transport, CancellationHandle::new())
                .await;
            assert!(
                matches!(result, Err(AuthError::ClientRegistrationServer { code, description: Some(description) })
                    if code == "invalid_client_metadata" && description == "request rejected"),
                "status {status} must parse the error body"
            );
        }

        // Any other non-2xx status keeps its status, even when the body is
        // shaped like an OAuth error, so a transient server error is not
        // mistaken for a permanent client error.
        for status in [403, 429, 500, 503] {
            let status = StatusCode::from_u16(status).unwrap();
            let transport = test_transport(
                status,
                br#"{"error":"invalid_client_metadata","error_description":"request rejected"}"#,
            );
            let result = request()
                .register(&transport, CancellationHandle::new())
                .await;
            assert!(
                matches!(result, Err(AuthError::HttpStatus(actual)) if actual == status),
                "status {status} must report the HTTP status"
            );
        }

        // A 500 with no body at all also reports the HTTP status.
        let transport = test_transport(StatusCode::INTERNAL_SERVER_ERROR, b"");
        let result = request()
            .register(&transport, CancellationHandle::new())
            .await;
        assert!(matches!(
            result,
            Err(AuthError::HttpStatus(StatusCode::INTERNAL_SERVER_ERROR))
        ));
    }

    #[test]
    fn client_registration_validates_endpoint_redirects_and_access_tokens() {
        let configuration = service_configuration();
        let redirect_uri = Url::parse("com.example.app:/oauth2redirect").unwrap();
        assert!(matches!(
            configuration
                .clone()
                .with_registration_endpoint(Url::parse("http://issuer.example/register").unwrap()),
            Err(AuthError::InvalidInput(
                "client registration endpoint must use HTTPS without user info or fragments"
            ))
        ));
        assert!(matches!(
            ClientRegistrationRequest::new(&configuration, vec![redirect_uri.clone()]),
            Err(AuthError::InvalidInput(
                "client registration endpoint is not configured"
            ))
        ));

        let configuration = configuration
            .with_registration_endpoint(Url::parse("https://issuer.example/register").unwrap())
            .unwrap();
        assert!(matches!(
            ClientRegistrationRequest::new(&configuration, vec![]),
            Err(AuthError::InvalidInput(
                "client registration requires at least one redirect URI"
            ))
        ));
        assert!(matches!(
            ClientRegistrationRequest::new(
                &configuration,
                vec![redirect_uri.clone(), redirect_uri]
            ),
            Err(AuthError::InvalidInput(
                "client registration contains a duplicate redirect URI"
            ))
        ));
        assert!(matches!(
            ClientRegistrationRequest::new(
                &configuration,
                vec![Url::parse("com.example.app:/oauth2redirect?state=unexpected").unwrap()]
            ),
            Err(AuthError::InvalidInput(
                "redirect URI query contains an authorization response parameter"
            ))
        ));
        assert!(matches!(
            ClientRegistrationRequest::new(
                &configuration,
                vec![Url::parse("com.example.app:/oauth2redirect").unwrap()]
            )
            .unwrap()
            .with_initial_access_token("not a bearer token"),
            Err(AuthError::InvalidInput(
                "initial access token is not a valid bearer token"
            ))
        ));
    }
}
