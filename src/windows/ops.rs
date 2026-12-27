use std::collections::BTreeMap;

use url::Url;

use crate::{
    revoke_token, AuthError, AuthenticationState, AuthorizationRequest, CancellationHandle,
    EndSessionRequest, HttpTransport, ReqwestTransport, RevocationTokenType, ServiceConfiguration,
};

use super::data::{
    ensure_unique_parameter_names, ConfigurationKind, ConfigurationSource, EndpointSelection,
    WindowsAuthorizationRequest, WindowsEndSessionRequest, WindowsEndSessionResponse,
    WindowsOperationError, WindowsParameter, WindowsRefreshRequest, WindowsRevocationRequest,
};
use super::loopback::{bind_loopback_listener, parse_redirect_template, wait_for_callback};

/// A resolved service configuration and the source of its endpoints.
type ResolvedConfiguration = (ServiceConfiguration, ConfigurationSource);

/// Resolves the service configuration from a request's endpoints.
///
/// Either both `authorization_endpoint` and `token_endpoint` must be supplied
/// for explicit configuration, or `issuer` for discovery; a single endpoint is
/// rejected. `Revocation` and `EndSession` operations require their named
/// endpoint with explicit endpoints, and `Oidc` operations reject a
/// `jwks_uri` with discovery.
async fn build_service_configuration(
    kind: ConfigurationKind,
    endpoints: EndpointSelection<'_>,
    transport: &dyn HttpTransport,
    cancellation: &CancellationHandle,
) -> std::result::Result<ResolvedConfiguration, WindowsOperationError> {
    let EndpointSelection {
        issuer,
        authorization_endpoint,
        token_endpoint,
        jwks_uri,
        named_endpoint,
        ..
    } = endpoints;
    match (authorization_endpoint, token_endpoint) {
        (Some(authorization_endpoint), Some(token_endpoint)) => {
            let authorization_endpoint = parse_endpoint(authorization_endpoint)?;
            let token_endpoint = parse_endpoint(token_endpoint)?;
            if matches!(
                kind,
                ConfigurationKind::Revocation | ConfigurationKind::EndSession
            ) {
                named_endpoint.ok_or(WindowsOperationError::InvalidEndpoint)?;
            }
            let configuration = ServiceConfiguration::new(authorization_endpoint, token_endpoint)?;
            Ok((configuration, ConfigurationSource::Explicit))
        }
        (None, None) => {
            if matches!(kind, ConfigurationKind::Oidc) && jwks_uri.is_some() {
                return Err(WindowsOperationError::InvalidIssuer);
            }
            let issuer = issuer.ok_or(WindowsOperationError::InvalidIssuer)?;
            // Core keeps the identifier exactly as given; the parse only keeps
            // the Windows error for a malformed issuer.
            Url::parse(issuer).map_err(|_| WindowsOperationError::InvalidIssuer)?;
            let configuration =
                ServiceConfiguration::discover(issuer, transport, cancellation.clone()).await?;
            Ok((configuration, ConfigurationSource::Discovered))
        }
        _ => Err(WindowsOperationError::InvalidEndpoint),
    }
}

/// Attaches the operation's endpoints to a resolved service configuration.
///
/// `Oidc` operations require `jwks_uri` to be paired with `issuer` when the
/// endpoints are explicit. `Revocation` and `EndSession` attach their named
/// endpoint, which is required with explicit endpoints and overrides the
/// discovered endpoint.
fn add_operation_endpoints(
    kind: ConfigurationKind,
    source: ConfigurationSource,
    endpoints: EndpointSelection<'_>,
    configuration: ServiceConfiguration,
) -> std::result::Result<ServiceConfiguration, WindowsOperationError> {
    let EndpointSelection {
        issuer,
        jwks_uri,
        named_endpoint,
        trusted_audiences,
        ..
    } = endpoints;
    // The first stage already rejected explicit `Revocation` and `EndSession`
    // endpoints without their named endpoint, so `None` here means discovery.
    let named_endpoint = named_endpoint.map(parse_endpoint).transpose()?;
    match kind {
        ConfigurationKind::Oidc => {
            let configuration = match (source, issuer, jwks_uri) {
                (ConfigurationSource::Discovered, ..) | (_, None, None) => configuration,
                (_, Some(issuer), Some(jwks_uri)) => {
                    Url::parse(issuer).map_err(|_| WindowsOperationError::InvalidIssuer)?;
                    let jwks_uri = parse_endpoint(jwks_uri)?;
                    configuration.with_id_token_validation(issuer, jwks_uri)?
                }
                _ => return Err(WindowsOperationError::InvalidIssuer),
            };
            attach_trusted_audiences(configuration, trusted_audiences)
        }
        ConfigurationKind::Revocation => match named_endpoint {
            Some(endpoint) => Ok(configuration.with_revocation_endpoint(endpoint)?),
            None => Ok(configuration),
        },
        ConfigurationKind::EndSession => match named_endpoint {
            Some(endpoint) => Ok(configuration.with_end_session_endpoint(endpoint)?),
            None => Ok(configuration),
        },
    }
}

/// Applies the request's trusted ID Token audiences, if it supplied any.
fn attach_trusted_audiences(
    mut configuration: ServiceConfiguration,
    trusted_audiences: &[String],
) -> std::result::Result<ServiceConfiguration, WindowsOperationError> {
    if !trusted_audiences.is_empty() {
        configuration = configuration.with_trusted_audiences(trusted_audiences.iter().cloned())?;
    }
    Ok(configuration)
}

/// Parses an endpoint URL, reporting a malformed URL as an invalid endpoint.
fn parse_endpoint(endpoint: &str) -> std::result::Result<Url, WindowsOperationError> {
    Url::parse(endpoint).map_err(|_| WindowsOperationError::InvalidEndpoint)
}

/// The endpoints of an authorize request, including the trusted ID Token
/// audiences the host supplied.
fn authorization_endpoints(request: &WindowsAuthorizationRequest) -> EndpointSelection<'_> {
    EndpointSelection {
        issuer: request.issuer.as_deref(),
        authorization_endpoint: request.authorization_endpoint.as_deref(),
        token_endpoint: request.token_endpoint.as_deref(),
        jwks_uri: request.jwks_uri.as_deref(),
        named_endpoint: None,
        trusted_audiences: request.trusted_audiences.as_slice(),
    }
}

/// The endpoints of a refresh request, including the trusted ID Token
/// audiences the host supplied.
fn refresh_endpoints(request: &WindowsRefreshRequest) -> EndpointSelection<'_> {
    EndpointSelection {
        issuer: request.issuer.as_deref(),
        authorization_endpoint: request.authorization_endpoint.as_deref(),
        token_endpoint: request.token_endpoint.as_deref(),
        jwks_uri: request.jwks_uri.as_deref(),
        named_endpoint: None,
        trusted_audiences: request.trusted_audiences.as_slice(),
    }
}

/// Builds the service configuration shared by all blocking operations.
///
/// Either both `authorization_endpoint` and `token_endpoint` must be supplied
/// for explicit configuration, or `issuer` for discovery; a single endpoint is
/// rejected. `Oidc` operations additionally take `jwks_uri`, which must be
/// paired with `issuer` when endpoints are explicit. `Revocation` and
/// `EndSession` take the endpoint they attach, which is required with explicit
/// endpoints and overrides the discovered endpoint.
pub(super) async fn build_configuration(
    kind: ConfigurationKind,
    endpoints: EndpointSelection<'_>,
    transport: &dyn HttpTransport,
    cancellation: &CancellationHandle,
) -> std::result::Result<ServiceConfiguration, WindowsOperationError> {
    let (configuration, source) =
        build_service_configuration(kind, endpoints, transport, cancellation).await?;
    add_operation_endpoints(kind, source, endpoints, configuration)
}

/// Builds the configuration of an authorize request, including the
/// request's RFC 9207 `iss` requirement. The requirement only adds to what
/// discovery reported; `false` never turns a discovered requirement off.
async fn authorization_configuration(
    request: &WindowsAuthorizationRequest,
    transport: &dyn HttpTransport,
    cancellation: &CancellationHandle,
) -> std::result::Result<ServiceConfiguration, WindowsOperationError> {
    let configuration = build_configuration(
        ConfigurationKind::Oidc,
        authorization_endpoints(request),
        transport,
        cancellation,
    )
    .await?;
    Ok(if request.authorization_response_iss_required {
        configuration.with_authorization_response_iss_required()
    } else {
        configuration
    })
}

pub(super) async fn authorize_with_browser<F>(
    request: WindowsAuthorizationRequest,
    cancellation: CancellationHandle,
    open_browser: F,
) -> std::result::Result<AuthenticationState, WindowsOperationError>
where
    F: FnOnce(&Url) -> std::result::Result<(), WindowsOperationError>,
{
    if cancellation.is_cancelled() {
        return Err(AuthError::Cancelled.into());
    }
    ensure_unique_parameter_names(&request.additional_parameters)?;
    ensure_unique_parameter_names(&request.additional_token_parameters)?;
    let redirect_template = parse_redirect_template(&request.redirect_uri)?;
    let transport = ReqwestTransport::new()?;
    let configuration = authorization_configuration(&request, &transport, &cancellation).await?;

    let listener = bind_loopback_listener(&redirect_template).await?;
    let port = listener.local_addr()?.port();
    let mut redirect_uri = redirect_template;
    redirect_uri
        .set_port(Some(port))
        .map_err(|_| WindowsOperationError::InvalidRedirectUri)?;

    let mut authorization_request = AuthorizationRequest::new(
        configuration,
        request.client_id,
        redirect_uri.clone(),
        request.scopes,
    )?;
    if let Some(max_age_seconds) = request.max_age_seconds {
        authorization_request = authorization_request.with_max_age(max_age_seconds);
    }
    for parameter in request.additional_parameters {
        authorization_request =
            authorization_request.with_additional_parameter(parameter.name, parameter.value)?;
    }
    for parameter in request.additional_token_parameters {
        authorization_request = authorization_request
            .with_additional_token_parameter(parameter.name, parameter.value)?;
    }
    let authorization = authorization_request.begin()?;
    open_browser(authorization.authorization_url())?;

    let callback = wait_for_callback(listener, redirect_uri.path(), cancellation.clone()).await?;
    let response = authorization.parse_redirect(&callback)?;
    let tokens = authorization
        .exchange_code(&transport, &response, cancellation)
        .await?;
    Ok(authorization.authentication_state(tokens)?)
}

pub(super) async fn refresh_with_windows_request(
    request: WindowsRefreshRequest,
    cancellation: CancellationHandle,
) -> std::result::Result<AuthenticationState, WindowsOperationError> {
    if cancellation.is_cancelled() {
        return Err(AuthError::Cancelled.into());
    }
    ensure_unique_parameter_names(&request.additional_parameters)?;
    let transport = ReqwestTransport::new()?;
    let configuration = build_configuration(
        ConfigurationKind::Oidc,
        refresh_endpoints(&request),
        &transport,
        &cancellation,
    )
    .await?;
    let additional_parameters: BTreeMap<String, String> = request
        .additional_parameters
        .into_iter()
        .map(|parameter| (parameter.name, parameter.value))
        .collect();
    let mut state = request.state;
    state
        .refresh_with_additional_parameters(
            &configuration,
            &request.client_id,
            &additional_parameters,
            &transport,
            cancellation,
        )
        .await?;
    Ok(state)
}

pub(super) async fn end_session_with_browser<F>(
    request: WindowsEndSessionRequest,
    cancellation: CancellationHandle,
    open_browser: F,
) -> std::result::Result<Option<WindowsEndSessionResponse>, WindowsOperationError>
where
    F: FnOnce(&Url) -> std::result::Result<(), WindowsOperationError>,
{
    if cancellation.is_cancelled() {
        return Err(AuthError::Cancelled.into());
    }
    let redirect_template = match request.post_logout_redirect_uri.as_deref() {
        Some(post_logout_redirect_uri) => Some(parse_redirect_template(post_logout_redirect_uri)?),
        None => None,
    };
    let transport = ReqwestTransport::new()?;
    let configuration = build_configuration(
        ConfigurationKind::EndSession,
        EndpointSelection {
            issuer: request.issuer.as_deref(),
            authorization_endpoint: request.authorization_endpoint.as_deref(),
            token_endpoint: request.token_endpoint.as_deref(),
            jwks_uri: None,
            named_endpoint: request.end_session_endpoint.as_deref(),
            trusted_audiences: &[],
        },
        &transport,
        &cancellation,
    )
    .await?;

    let mut end_session_request = EndSessionRequest::new(&configuration, request.client_id)?;
    if let Some(id_token_hint) = request.id_token_hint {
        end_session_request = end_session_request.with_id_token_hint(id_token_hint)?;
    }
    if let Some(logout_hint) = request.logout_hint {
        end_session_request = end_session_request.with_logout_hint(logout_hint)?;
    }
    if let Some(ui_locales) = request.ui_locales {
        end_session_request = end_session_request.with_ui_locales(ui_locales)?;
    }
    let Some(redirect_template) = redirect_template else {
        let session = end_session_request.begin()?;
        open_browser(session.end_session_url())?;
        return Ok(None);
    };

    let listener = bind_loopback_listener(&redirect_template).await?;
    let port = listener.local_addr()?.port();
    let mut redirect_uri = redirect_template;
    redirect_uri
        .set_port(Some(port))
        .map_err(|_| WindowsOperationError::InvalidRedirectUri)?;
    end_session_request =
        end_session_request.with_post_logout_redirect_uri(redirect_uri.clone())?;
    let session = end_session_request.begin()?;
    open_browser(session.end_session_url())?;

    let callback = wait_for_callback(listener, redirect_uri.path(), cancellation.clone()).await?;
    let response = session.parse_redirect(&callback)?;
    let additional_parameters = response
        .additional_parameters()
        .iter()
        .map(|(name, value)| WindowsParameter {
            name: name.clone(),
            value: value.clone(),
        })
        .collect();
    Ok(Some(WindowsEndSessionResponse {
        state: response.state().to_owned(),
        additional_parameters,
    }))
}

pub(super) async fn revoke_with_windows_request(
    request: WindowsRevocationRequest,
    cancellation: CancellationHandle,
) -> std::result::Result<(), WindowsOperationError> {
    if cancellation.is_cancelled() {
        return Err(AuthError::Cancelled.into());
    }
    let token_type_hint = match request.token_type_hint.as_deref() {
        None => None,
        Some("access_token") => Some(RevocationTokenType::AccessToken),
        Some("refresh_token") => Some(RevocationTokenType::RefreshToken),
        Some(_) => {
            return Err(AuthError::InvalidInput(
                "token type hint must be access_token or refresh_token",
            )
            .into());
        }
    };
    let transport = ReqwestTransport::new()?;
    let configuration = build_configuration(
        ConfigurationKind::Revocation,
        EndpointSelection {
            issuer: request.issuer.as_deref(),
            authorization_endpoint: request.authorization_endpoint.as_deref(),
            token_endpoint: request.token_endpoint.as_deref(),
            jwks_uri: None,
            named_endpoint: request.revocation_endpoint.as_deref(),
            trusted_audiences: &[],
        },
        &transport,
        &cancellation,
    )
    .await?;
    revoke_token(
        &configuration,
        &request.client_id,
        &request.token,
        token_type_hint,
        &transport,
        cancellation,
    )
    .await?;
    Ok(())
}

/// Reads the validated ID Token claims of serialized authentication state as
/// JSON: an object, or `null` when the state has no readable ID Token. State
/// saved by earlier versions takes the claims from its stored ID Token.
pub(super) fn id_token_claims_json(state_json: &str) -> serde_json::Result<String> {
    let state: AuthenticationState = serde_json::from_str(state_json)?;
    serde_json::to_string(&state.id_token_claims())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id_token::tests::ScriptedTransport;
    use crate::TokenResponse;
    use std::collections::BTreeSet;
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, SocketAddrV6};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    #[tokio::test]
    async fn revocation_honors_cancellation_before_network_setup() {
        let cancellation = CancellationHandle::new();
        cancellation.cancel();
        let request = WindowsRevocationRequest {
            issuer: None,
            authorization_endpoint: None,
            token_endpoint: None,
            revocation_endpoint: None,
            client_id: "native-client".to_owned(),
            token: "refresh-token".to_owned(),
            token_type_hint: Some("refresh_token".to_owned()),
        };

        assert!(matches!(
            revoke_with_windows_request(request, cancellation).await,
            Err(WindowsOperationError::Core(AuthError::Cancelled))
        ));
    }

    #[tokio::test]
    async fn revoke_rejects_invalid_token_type_hint_before_discovery() {
        let request = WindowsRevocationRequest {
            issuer: Some("https://issuer.example".to_owned()),
            authorization_endpoint: None,
            token_endpoint: None,
            revocation_endpoint: None,
            client_id: "native-client".to_owned(),
            token: "refresh-token".to_owned(),
            token_type_hint: Some("id_token".to_owned()),
        };

        assert!(matches!(
            revoke_with_windows_request(request, CancellationHandle::new()).await,
            Err(WindowsOperationError::Core(AuthError::InvalidInput(
                "token type hint must be access_token or refresh_token"
            )))
        ));
    }

    #[tokio::test]
    async fn authorization_opens_external_url_and_exchanges_validated_callback() {
        let provider = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let provider_port = provider.local_addr().unwrap().port();
        let issuer = format!("http://127.0.0.1:{provider_port}");
        let authorization_endpoint = format!("{issuer}/authorize");
        let token_endpoint = format!("{issuer}/token");
        let provider_task = tokio::spawn(async move {
            let (mut stream, _) = provider.accept().await.unwrap();
            read_http_request(&mut stream).await;
            write_http_response(
                &mut stream,
                r#"{"access_token":"access","token_type":"Bearer"}"#,
            )
            .await;
        });

        let request = WindowsAuthorizationRequest {
            issuer: None,
            authorization_endpoint: Some(authorization_endpoint),
            token_endpoint: Some(token_endpoint),
            jwks_uri: None,
            client_id: "windows-client".to_owned(),
            redirect_uri: "http://127.0.0.1/oauth/callback".to_owned(),
            scopes: vec!["profile".to_owned()],
            max_age_seconds: None,
            additional_parameters: Vec::new(),
            additional_token_parameters: Vec::new(),
            trusted_audiences: Vec::new(),
            authorization_response_iss_required: false,
        };
        let runtime = tokio::runtime::Handle::current();
        let state = authorize_with_browser(request, CancellationHandle::new(), move |url| {
            let redirect = url
                .query_pairs()
                .find_map(|(name, value)| (name == "redirect_uri").then_some(value.into_owned()))
                .unwrap();
            let state = url
                .query_pairs()
                .find_map(|(name, value)| (name == "state").then_some(value.into_owned()))
                .unwrap();
            let mut callback = Url::parse(&redirect).unwrap();
            callback
                .query_pairs_mut()
                .append_pair("code", "authorization-code")
                .append_pair("state", &state);
            runtime.spawn(async move {
                let target = format!(
                    "{}?{}",
                    callback.path(),
                    callback.query().expect("callback has query parameters")
                );
                let _ = send_request(callback.port().unwrap(), &target).await;
            });
            Ok(())
        })
        .await
        .unwrap();
        provider_task.await.unwrap();
        assert_eq!(state.token_response().access_token, "access");
    }

    /// RFC 8252 §7.3: an `http://[::1]` template binds the loopback listener
    /// on `::1`, the authorization URL carries the bracketed redirect URI,
    /// and the callback arrives on the IPv6 listener with a
    /// `Host: [::1]:<port>` header.
    #[tokio::test]
    async fn authorization_completes_over_an_ipv6_loopback_listener() {
        let provider = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let provider_port = provider.local_addr().unwrap().port();
        let issuer = format!("http://127.0.0.1:{provider_port}");
        let authorization_endpoint = format!("{issuer}/authorize");
        let token_endpoint = format!("{issuer}/token");
        let provider_task = tokio::spawn(async move {
            let (mut stream, _) = provider.accept().await.unwrap();
            read_http_request(&mut stream).await;
            write_http_response(
                &mut stream,
                r#"{"access_token":"access","token_type":"Bearer"}"#,
            )
            .await;
        });

        let request = WindowsAuthorizationRequest {
            issuer: None,
            authorization_endpoint: Some(authorization_endpoint),
            token_endpoint: Some(token_endpoint),
            jwks_uri: None,
            client_id: "windows-client".to_owned(),
            redirect_uri: "http://[::1]/oauth/callback".to_owned(),
            scopes: vec!["profile".to_owned()],
            max_age_seconds: None,
            additional_parameters: Vec::new(),
            additional_token_parameters: Vec::new(),
            trusted_audiences: Vec::new(),
            authorization_response_iss_required: false,
        };
        let runtime = tokio::runtime::Handle::current();
        // Retain the callback sender: a connection failure panics inside it,
        // and awaiting the handle below turns that panic into a test failure
        // instead of a detached task's problem. The timeout bounds the wait
        // so a binding regression (the listener advertised as [::1] but
        // bound to IPv4) fails the test instead of hanging the suite.
        let sender: std::sync::Arc<std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>> =
            std::sync::Arc::new(std::sync::Mutex::new(None));
        let sender_for_closure = sender.clone();
        let state = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            authorize_with_browser(request, CancellationHandle::new(), move |url| {
                let redirect = url
                    .query_pairs()
                    .find_map(|(name, value)| {
                        (name == "redirect_uri").then_some(value.into_owned())
                    })
                    .unwrap();
                // The port-substituted redirect URI keeps the bracketed IPv6 host.
                assert!(redirect.starts_with("http://[::1]:"), "{redirect}");
                let state = url
                    .query_pairs()
                    .find_map(|(name, value)| (name == "state").then_some(value.into_owned()))
                    .unwrap();
                let mut callback = Url::parse(&redirect).unwrap();
                callback
                    .query_pairs_mut()
                    .append_pair("code", "authorization-code")
                    .append_pair("state", &state);
                *sender_for_closure.lock().unwrap() = Some(runtime.spawn(async move {
                    let target = format!(
                        "{}?{}",
                        callback.path(),
                        callback.query().expect("callback has query parameters")
                    );
                    let _ = send_request_v6(callback.port().unwrap(), &target).await;
                }));
                Ok(())
            }),
        )
        .await
        .expect("authorization timed out waiting for the IPv6 callback")
        .unwrap();
        let sender_task = sender
            .lock()
            .unwrap()
            .take()
            .expect("the browser hook sent no callback");
        sender_task.await.unwrap();
        provider_task.await.unwrap();
        assert_eq!(state.token_response().access_token, "access");
    }

    /// `max_age_seconds` must reach the core request: the authorization URL
    /// carries `max_age`, and the code exchange applies the `auth_time` check.
    ///
    /// A signed ID Token cannot come from a local test provider here (see
    /// `authorize_applies_the_requests_trusted_audiences_to_the_configuration`),
    /// so the provider returns a token response without an ID Token, which a
    /// requested `max_age` rejects. The core tests in `authorization::session`
    /// cover signed tokens with a missing, stale, or fresh `auth_time`.
    #[tokio::test]
    async fn integrated_authorize_sends_max_age_and_requires_an_id_token_on_exchange() {
        let provider = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let provider_port = provider.local_addr().unwrap().port();
        let issuer = format!("http://127.0.0.1:{provider_port}");
        let provider_task = tokio::spawn(async move {
            let (mut stream, _) = provider.accept().await.unwrap();
            read_http_request(&mut stream).await;
            write_http_response(
                &mut stream,
                r#"{"access_token":"access","token_type":"Bearer"}"#,
            )
            .await;
        });

        let request = WindowsAuthorizationRequest {
            issuer: None,
            authorization_endpoint: Some(format!("{issuer}/authorize")),
            token_endpoint: Some(format!("{issuer}/token")),
            jwks_uri: None,
            client_id: "windows-client".to_owned(),
            redirect_uri: "http://127.0.0.1/oauth/callback".to_owned(),
            scopes: vec!["profile".to_owned()],
            max_age_seconds: Some(120),
            additional_parameters: Vec::new(),
            additional_token_parameters: Vec::new(),
            trusted_audiences: Vec::new(),
            authorization_response_iss_required: false,
        };
        let runtime = tokio::runtime::Handle::current();
        let sent_max_age = std::sync::Arc::new(std::sync::Mutex::new(None));
        let recorded_max_age = sent_max_age.clone();
        let result = authorize_with_browser(request, CancellationHandle::new(), move |url| {
            let parameter = |wanted: &str| {
                url.query_pairs()
                    .find_map(|(name, value)| (name == wanted).then_some(value.into_owned()))
            };
            *recorded_max_age.lock().unwrap() = parameter("max_age");
            let mut callback = Url::parse(&parameter("redirect_uri").unwrap()).unwrap();
            callback
                .query_pairs_mut()
                .append_pair("code", "authorization-code")
                .append_pair("state", &parameter("state").unwrap());
            runtime.spawn(async move {
                let target = format!(
                    "{}?{}",
                    callback.path(),
                    callback.query().expect("callback has query parameters")
                );
                let _ = send_request(callback.port().unwrap(), &target).await;
            });
            Ok(())
        })
        .await;
        provider_task.await.unwrap();

        assert_eq!(sent_max_age.lock().unwrap().as_deref(), Some("120"));
        assert!(matches!(
            result,
            Err(WindowsOperationError::Core(AuthError::InvalidIdToken(
                "max_age was requested but the token response has no ID Token"
            )))
        ));
    }

    #[tokio::test]
    async fn integrated_authorize_rejects_a_callback_with_a_mismatched_iss() {
        // Explicit endpoints with an issuer (and JWKS) enable the iss check.
        // A non-openid scope keeps the flow from fetching the JWKS endpoint,
        // so the configuration never needs a live issuer.
        let request = WindowsAuthorizationRequest {
            issuer: Some("https://issuer.example".to_owned()),
            authorization_endpoint: Some("http://127.0.0.1/authorize".to_owned()),
            token_endpoint: Some("http://127.0.0.1/token".to_owned()),
            jwks_uri: Some("https://issuer.example/keys".to_owned()),
            client_id: "windows-client".to_owned(),
            redirect_uri: "http://127.0.0.1/oauth/callback".to_owned(),
            scopes: vec!["profile".to_owned()],
            max_age_seconds: None,
            additional_parameters: Vec::new(),
            additional_token_parameters: Vec::new(),
            trusted_audiences: Vec::new(),
            authorization_response_iss_required: false,
        };
        let result = authorize_with_browser(request, CancellationHandle::new(), move |url| {
            let redirect = url
                .query_pairs()
                .find_map(|(name, value)| (name == "redirect_uri").then_some(value.into_owned()))
                .unwrap();
            let state = url
                .query_pairs()
                .find_map(|(name, value)| (name == "state").then_some(value.into_owned()))
                .unwrap();
            let mut callback = Url::parse(&redirect).unwrap();
            callback
                .query_pairs_mut()
                .append_pair("code", "authorization-code")
                .append_pair("state", &state)
                .append_pair("iss", "https://attacker.example");
            let target = format!(
                "{}?{}",
                callback.path(),
                callback.query().expect("callback has query parameters")
            );
            let port = callback.port().unwrap();
            tokio::spawn(async move {
                let _ = send_request(port, &target).await;
            });
            Ok(())
        })
        .await;

        // The mismatched iss fails core validation before the token
        // exchange, so no token request is made.
        assert!(matches!(
            result,
            Err(WindowsOperationError::Core(
                AuthError::InvalidAuthorizationResponse("iss does not match the configured issuer")
            ))
        ));
    }

    #[tokio::test]
    async fn integrated_authorize_rejects_a_callback_without_iss_when_the_request_requires_it() {
        // Explicit endpoints with an issuer, and the request's iss
        // requirement. A non-openid scope keeps the flow from fetching the
        // JWKS endpoint, so the configuration never needs a live issuer.
        let request = WindowsAuthorizationRequest {
            issuer: Some("https://issuer.example".to_owned()),
            authorization_endpoint: Some("http://127.0.0.1/authorize".to_owned()),
            token_endpoint: Some("http://127.0.0.1/token".to_owned()),
            jwks_uri: Some("https://issuer.example/keys".to_owned()),
            client_id: "windows-client".to_owned(),
            redirect_uri: "http://127.0.0.1/oauth/callback".to_owned(),
            scopes: vec!["profile".to_owned()],
            max_age_seconds: None,
            additional_parameters: Vec::new(),
            additional_token_parameters: Vec::new(),
            trusted_audiences: Vec::new(),
            authorization_response_iss_required: true,
        };
        let result = authorize_with_browser(request, CancellationHandle::new(), move |url| {
            let redirect = url
                .query_pairs()
                .find_map(|(name, value)| (name == "redirect_uri").then_some(value.into_owned()))
                .unwrap();
            let state = url
                .query_pairs()
                .find_map(|(name, value)| (name == "state").then_some(value.into_owned()))
                .unwrap();
            let mut callback = Url::parse(&redirect).unwrap();
            callback
                .query_pairs_mut()
                .append_pair("code", "authorization-code")
                .append_pair("state", &state);
            let target = format!(
                "{}?{}",
                callback.path(),
                callback.query().expect("callback has query parameters")
            );
            let port = callback.port().unwrap();
            tokio::spawn(async move {
                let _ = send_request(port, &target).await;
            });
            Ok(())
        })
        .await;

        // The missing iss fails core validation before the token exchange,
        // so no token request is made.
        assert!(matches!(
            result,
            Err(WindowsOperationError::Core(
                AuthError::InvalidAuthorizationResponse(
                    "iss is required by the authorization server"
                )
            ))
        ));
    }

    #[tokio::test]
    async fn authorize_rejects_duplicate_additional_parameter_names() {
        let request = WindowsAuthorizationRequest {
            issuer: None,
            authorization_endpoint: Some("https://issuer.example/authorize".to_owned()),
            token_endpoint: Some("https://issuer.example/token".to_owned()),
            jwks_uri: None,
            client_id: "windows-client".to_owned(),
            redirect_uri: "http://127.0.0.1/oauth/callback".to_owned(),
            scopes: vec!["openid".to_owned()],
            max_age_seconds: None,
            additional_parameters: vec![
                WindowsParameter {
                    name: "prompt".to_owned(),
                    value: "login".to_owned(),
                },
                WindowsParameter {
                    name: "prompt".to_owned(),
                    value: "none".to_owned(),
                },
            ],
            additional_token_parameters: Vec::new(),
            trusted_audiences: Vec::new(),
            authorization_response_iss_required: false,
        };

        assert!(matches!(
            authorize_with_browser(request, CancellationHandle::new(), |_| Ok(())).await,
            Err(WindowsOperationError::DuplicateParameter)
        ));
    }

    #[tokio::test]
    async fn authorize_rejects_duplicate_additional_token_parameter_names() {
        let request = WindowsAuthorizationRequest {
            issuer: None,
            authorization_endpoint: Some("https://issuer.example/authorize".to_owned()),
            token_endpoint: Some("https://issuer.example/token".to_owned()),
            jwks_uri: None,
            client_id: "windows-client".to_owned(),
            redirect_uri: "http://127.0.0.1/oauth/callback".to_owned(),
            scopes: vec!["openid".to_owned()],
            max_age_seconds: None,
            additional_parameters: Vec::new(),
            additional_token_parameters: vec![
                WindowsParameter {
                    name: "prompt".to_owned(),
                    value: "login".to_owned(),
                },
                WindowsParameter {
                    name: "prompt".to_owned(),
                    value: "none".to_owned(),
                },
            ],
            trusted_audiences: Vec::new(),
            authorization_response_iss_required: false,
        };

        assert!(matches!(
            authorize_with_browser(request, CancellationHandle::new(), |_| Ok(())).await,
            Err(WindowsOperationError::DuplicateParameter)
        ));
    }

    #[tokio::test]
    async fn authorize_rejects_duplicate_parameter_names_before_discovery() {
        let request = WindowsAuthorizationRequest {
            issuer: Some("https://issuer.example".to_owned()),
            authorization_endpoint: None,
            token_endpoint: None,
            jwks_uri: None,
            client_id: "windows-client".to_owned(),
            redirect_uri: "http://127.0.0.1/oauth/callback".to_owned(),
            scopes: vec!["openid".to_owned()],
            max_age_seconds: None,
            additional_parameters: vec![
                WindowsParameter {
                    name: "prompt".to_owned(),
                    value: "login".to_owned(),
                },
                WindowsParameter {
                    name: "prompt".to_owned(),
                    value: "none".to_owned(),
                },
            ],
            additional_token_parameters: Vec::new(),
            trusted_audiences: Vec::new(),
            authorization_response_iss_required: false,
        };

        assert!(matches!(
            authorize_with_browser(request, CancellationHandle::new(), |_| Ok(())).await,
            Err(WindowsOperationError::DuplicateParameter)
        ));
    }

    #[tokio::test]
    async fn authorize_rejects_invalid_redirect_uri_before_discovery() {
        let request = WindowsAuthorizationRequest {
            issuer: Some("https://issuer.example".to_owned()),
            authorization_endpoint: None,
            token_endpoint: None,
            jwks_uri: None,
            client_id: "windows-client".to_owned(),
            redirect_uri: "http://localhost/oauth/callback".to_owned(),
            scopes: vec!["openid".to_owned()],
            max_age_seconds: None,
            additional_parameters: Vec::new(),
            additional_token_parameters: Vec::new(),
            trusted_audiences: Vec::new(),
            authorization_response_iss_required: false,
        };

        assert!(matches!(
            authorize_with_browser(request, CancellationHandle::new(), |_| Ok(())).await,
            Err(WindowsOperationError::InvalidRedirectUri)
        ));
    }

    #[tokio::test]
    async fn authorization_configuration_applies_the_requests_iss_requirement() {
        fn request(required: bool) -> WindowsAuthorizationRequest {
            WindowsAuthorizationRequest {
                issuer: Some("https://issuer.example".to_owned()),
                authorization_endpoint: Some("https://issuer.example/authorize".to_owned()),
                token_endpoint: Some("https://issuer.example/token".to_owned()),
                jwks_uri: Some("https://issuer.example/keys".to_owned()),
                client_id: "windows-client".to_owned(),
                redirect_uri: "http://127.0.0.1/oauth/callback".to_owned(),
                scopes: vec!["openid".to_owned()],
                max_age_seconds: None,
                additional_parameters: Vec::new(),
                additional_token_parameters: Vec::new(),
                trusted_audiences: Vec::new(),
                authorization_response_iss_required: required,
            }
        }

        let transport = ScriptedTransport::new(Vec::new(), false);
        let cancellation = CancellationHandle::new();
        for required in [true, false] {
            let configuration =
                authorization_configuration(&request(required), &transport, &cancellation)
                    .await
                    .unwrap();
            assert_eq!(
                configuration.authorization_response_iss_required(),
                required
            );
        }
    }

    #[tokio::test]
    async fn integrated_authorize_accepts_a_callback_with_a_matching_iss() {
        let provider = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let provider_port = provider.local_addr().unwrap().port();
        let issuer = format!("http://127.0.0.1:{provider_port}");
        let provider_task = tokio::spawn(async move {
            let (mut stream, _) = provider.accept().await.unwrap();
            read_http_request(&mut stream).await;
            write_http_response(
                &mut stream,
                r#"{"access_token":"access","token_type":"Bearer"}"#,
            )
            .await;
        });

        let request = WindowsAuthorizationRequest {
            issuer: Some("https://issuer.example".to_owned()),
            authorization_endpoint: Some(format!("{issuer}/authorize")),
            token_endpoint: Some(format!("{issuer}/token")),
            jwks_uri: Some("https://issuer.example/keys".to_owned()),
            client_id: "windows-client".to_owned(),
            redirect_uri: "http://127.0.0.1/oauth/callback".to_owned(),
            scopes: vec!["profile".to_owned()],
            max_age_seconds: None,
            additional_parameters: Vec::new(),
            additional_token_parameters: Vec::new(),
            trusted_audiences: Vec::new(),
            authorization_response_iss_required: false,
        };
        let state = authorize_with_browser(request, CancellationHandle::new(), move |url| {
            let redirect = url
                .query_pairs()
                .find_map(|(name, value)| (name == "redirect_uri").then_some(value.into_owned()))
                .unwrap();
            let state = url
                .query_pairs()
                .find_map(|(name, value)| (name == "state").then_some(value.into_owned()))
                .unwrap();
            let mut callback = Url::parse(&redirect).unwrap();
            callback
                .query_pairs_mut()
                .append_pair("code", "authorization-code")
                .append_pair("state", &state)
                .append_pair("iss", "https://issuer.example");
            let target = format!(
                "{}?{}",
                callback.path(),
                callback.query().expect("callback has query parameters")
            );
            let port = callback.port().unwrap();
            tokio::spawn(async move {
                let _ = send_request(port, &target).await;
            });
            Ok(())
        })
        .await
        .unwrap();
        provider_task.await.unwrap();
        assert_eq!(state.token_response().access_token, "access");
    }

    #[tokio::test]
    async fn refresh_honors_cancellation_before_network_setup() {
        let cancellation = CancellationHandle::new();
        cancellation.cancel();
        let request = WindowsRefreshRequest {
            issuer: None,
            authorization_endpoint: None,
            token_endpoint: None,
            jwks_uri: None,
            client_id: "native-client".to_owned(),
            state: AuthenticationState::new(TokenResponse {
                access_token: "access".to_owned(),
                token_type: "Bearer".to_owned(),
                expires_in: None,
                refresh_token: Some("refresh-token".to_owned()),
                scope: None,
                id_token: None,
                additional_parameters: BTreeMap::new(),
            })
            .unwrap(),
            additional_parameters: Vec::new(),
            trusted_audiences: Vec::new(),
        };

        assert!(matches!(
            refresh_with_windows_request(request, cancellation).await,
            Err(WindowsOperationError::Core(AuthError::Cancelled))
        ));
    }

    #[tokio::test]
    async fn refresh_exchanges_refresh_token_and_updates_state() {
        let provider = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let provider_port = provider.local_addr().unwrap().port();
        let issuer = format!("http://127.0.0.1:{provider_port}");
        let provider_task = tokio::spawn(async move {
            let (mut stream, _) = provider.accept().await.unwrap();
            let request = read_http_request(&mut stream).await;
            let request = String::from_utf8(request).unwrap();
            assert!(request.contains("POST /token HTTP/1.1"));
            assert!(request.contains("grant_type=refresh_token"));
            assert!(request.contains("refresh_token=old-refresh-token"));
            assert!(request.contains("client_id=windows-client"));
            assert!(request.contains("prompt=none"));
            write_http_response(
                &mut stream,
                r#"{"access_token":"new-access","token_type":"Bearer","expires_in":3600,"refresh_token":"new-refresh-token"}"#,
            )
            .await;
        });

        let request = WindowsRefreshRequest {
            issuer: None,
            authorization_endpoint: Some(format!("{issuer}/authorize")),
            token_endpoint: Some(format!("{issuer}/token")),
            jwks_uri: None,
            client_id: "windows-client".to_owned(),
            state: AuthenticationState::new(TokenResponse {
                access_token: "access".to_owned(),
                token_type: "Bearer".to_owned(),
                expires_in: None,
                refresh_token: Some("old-refresh-token".to_owned()),
                scope: Some("profile".to_owned()),
                id_token: None,
                additional_parameters: BTreeMap::new(),
            })
            .unwrap(),
            additional_parameters: vec![WindowsParameter {
                name: "prompt".to_owned(),
                value: "none".to_owned(),
            }],
            trusted_audiences: Vec::new(),
        };

        let refreshed = refresh_with_windows_request(request, CancellationHandle::new())
            .await
            .unwrap();
        provider_task.await.unwrap();
        assert_eq!(refreshed.token_response().access_token, "new-access");
        assert_eq!(
            refreshed.token_response().refresh_token.as_deref(),
            Some("new-refresh-token")
        );
        assert!(refreshed.expires_at().is_some());
    }

    #[tokio::test]
    async fn refresh_rejects_duplicate_additional_parameter_names() {
        let request = WindowsRefreshRequest {
            issuer: None,
            authorization_endpoint: Some("https://issuer.example/authorize".to_owned()),
            token_endpoint: Some("https://issuer.example/token".to_owned()),
            jwks_uri: None,
            client_id: "native-client".to_owned(),
            state: AuthenticationState::new(TokenResponse {
                access_token: "access".to_owned(),
                token_type: "Bearer".to_owned(),
                expires_in: None,
                refresh_token: Some("refresh-token".to_owned()),
                scope: None,
                id_token: None,
                additional_parameters: BTreeMap::new(),
            })
            .unwrap(),
            additional_parameters: vec![
                WindowsParameter {
                    name: "prompt".to_owned(),
                    value: "none".to_owned(),
                },
                WindowsParameter {
                    name: "prompt".to_owned(),
                    value: "consent".to_owned(),
                },
            ],
            trusted_audiences: Vec::new(),
        };

        assert!(matches!(
            refresh_with_windows_request(request, CancellationHandle::new()).await,
            Err(WindowsOperationError::DuplicateParameter)
        ));
    }

    #[tokio::test]
    async fn refresh_rejects_duplicate_additional_parameter_names_before_discovery() {
        let request = WindowsRefreshRequest {
            issuer: Some("https://issuer.example".to_owned()),
            authorization_endpoint: None,
            token_endpoint: None,
            jwks_uri: None,
            client_id: "native-client".to_owned(),
            state: AuthenticationState::new(TokenResponse {
                access_token: "access".to_owned(),
                token_type: "Bearer".to_owned(),
                expires_in: None,
                refresh_token: Some("refresh-token".to_owned()),
                scope: None,
                id_token: None,
                additional_parameters: BTreeMap::new(),
            })
            .unwrap(),
            additional_parameters: vec![
                WindowsParameter {
                    name: "prompt".to_owned(),
                    value: "none".to_owned(),
                },
                WindowsParameter {
                    name: "prompt".to_owned(),
                    value: "consent".to_owned(),
                },
            ],
            trusted_audiences: Vec::new(),
        };

        assert!(matches!(
            refresh_with_windows_request(request, CancellationHandle::new()).await,
            Err(WindowsOperationError::DuplicateParameter)
        ));
    }

    #[tokio::test]
    async fn end_session_honors_cancellation_before_network_setup() {
        let cancellation = CancellationHandle::new();
        cancellation.cancel();
        let request = WindowsEndSessionRequest {
            issuer: None,
            authorization_endpoint: None,
            token_endpoint: None,
            end_session_endpoint: None,
            client_id: "native-client".to_owned(),
            id_token_hint: None,
            logout_hint: None,
            ui_locales: None,
            post_logout_redirect_uri: None,
        };

        assert!(matches!(
            end_session_with_browser(request, cancellation, |_| Ok(())).await,
            Err(WindowsOperationError::Core(AuthError::Cancelled))
        ));
    }

    #[tokio::test]
    async fn end_session_without_redirect_opens_browser_and_returns_no_result() {
        let opened = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
        let opened_for_browser = opened.clone();
        let request = WindowsEndSessionRequest {
            issuer: None,
            authorization_endpoint: Some("https://issuer.example/authorize".to_owned()),
            token_endpoint: Some("https://issuer.example/token".to_owned()),
            end_session_endpoint: Some("https://issuer.example/endsession".to_owned()),
            client_id: "native-client".to_owned(),
            id_token_hint: Some("id-token-hint".to_owned()),
            logout_hint: None,
            ui_locales: None,
            post_logout_redirect_uri: None,
        };

        let result = end_session_with_browser(request, CancellationHandle::new(), move |url| {
            *opened_for_browser.lock().unwrap() = Some(url.as_str().to_owned());
            Ok(())
        })
        .await
        .unwrap();

        assert!(result.is_none());
        let opened = Url::parse(opened.lock().unwrap().as_ref().unwrap()).unwrap();
        let query = opened.query().unwrap_or_default();
        assert!(query.contains("client_id=native-client"));
        assert!(query.contains("id_token_hint=id-token-hint"));
        assert!(!query.contains("state"));
        assert!(!query.contains("post_logout_redirect_uri"));
    }

    #[tokio::test]
    async fn end_session_sends_logout_hint_and_ui_locales() {
        let opened = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
        let opened_for_browser = opened.clone();
        let request = WindowsEndSessionRequest {
            issuer: None,
            authorization_endpoint: Some("https://issuer.example/authorize".to_owned()),
            token_endpoint: Some("https://issuer.example/token".to_owned()),
            end_session_endpoint: Some("https://issuer.example/endsession".to_owned()),
            client_id: "native-client".to_owned(),
            id_token_hint: None,
            logout_hint: Some("user@example.com".to_owned()),
            ui_locales: Some("en-US de-DE".to_owned()),
            post_logout_redirect_uri: None,
        };

        let result = end_session_with_browser(request, CancellationHandle::new(), move |url| {
            *opened_for_browser.lock().unwrap() = Some(url.as_str().to_owned());
            Ok(())
        })
        .await
        .unwrap();

        assert!(result.is_none());
        let opened = Url::parse(opened.lock().unwrap().as_ref().unwrap()).unwrap();
        let parameters: std::collections::BTreeMap<_, _> =
            opened.query_pairs().into_owned().collect();
        assert_eq!(
            parameters.get("logout_hint").map(String::as_str),
            Some("user@example.com")
        );
        assert_eq!(
            parameters.get("ui_locales").map(String::as_str),
            Some("en-US de-DE")
        );
    }

    #[tokio::test]
    async fn end_session_with_redirect_validates_callback() {
        let opened = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
        let opened_for_browser = opened.clone();
        let request = WindowsEndSessionRequest {
            issuer: None,
            authorization_endpoint: Some("https://issuer.example/authorize".to_owned()),
            token_endpoint: Some("https://issuer.example/token".to_owned()),
            end_session_endpoint: Some("https://issuer.example/endsession".to_owned()),
            client_id: "native-client".to_owned(),
            id_token_hint: None,
            logout_hint: None,
            ui_locales: None,
            post_logout_redirect_uri: Some("http://127.0.0.1/logout/callback".to_owned()),
        };
        let runtime = tokio::runtime::Handle::current();
        let response = end_session_with_browser(request, CancellationHandle::new(), move |url| {
            let redirect = url
                .query_pairs()
                .find_map(|(name, value)| {
                    (name == "post_logout_redirect_uri").then_some(value.into_owned())
                })
                .unwrap();
            let state = url
                .query_pairs()
                .find_map(|(name, value)| (name == "state").then_some(value.into_owned()))
                .unwrap();
            let mut callback = Url::parse(&redirect).unwrap();
            callback
                .query_pairs_mut()
                .append_pair("state", &state)
                .append_pair("extra", "logout-extra");
            *opened_for_browser.lock().unwrap() = Some(url.as_str().to_owned());
            let target = format!(
                "{}?{}",
                callback.path(),
                callback.query().expect("callback has query parameters")
            );
            let callback_port = callback.port().unwrap();
            runtime.spawn(async move {
                let _ = send_request(callback_port, &target).await;
            });
            Ok(())
        })
        .await
        .unwrap()
        .expect("a requested post-logout redirect yields a validated response");

        let opened = Url::parse(opened.lock().unwrap().as_ref().unwrap()).unwrap();
        let expected_state = opened
            .query_pairs()
            .find(|(name, _)| name.as_ref() == "state")
            .map(|(_, value)| value.into_owned())
            .unwrap();
        assert_eq!(response.state, expected_state);
        assert_eq!(
            response.additional_parameters,
            vec![WindowsParameter {
                name: "extra".to_owned(),
                value: "logout-extra".to_owned(),
            }]
        );
    }

    #[tokio::test]
    async fn end_session_rejects_invalid_post_logout_redirect_uri_before_discovery() {
        let request = WindowsEndSessionRequest {
            issuer: Some("https://issuer.example".to_owned()),
            authorization_endpoint: None,
            token_endpoint: None,
            end_session_endpoint: None,
            client_id: "native-client".to_owned(),
            id_token_hint: None,
            logout_hint: None,
            ui_locales: None,
            post_logout_redirect_uri: Some("http://localhost/logout/callback".to_owned()),
        };

        assert!(matches!(
            end_session_with_browser(request, CancellationHandle::new(), |_| Ok::<
                (),
                WindowsOperationError,
            >(()))
            .await,
            Err(WindowsOperationError::InvalidRedirectUri)
        ));
    }

    #[test]
    fn explicit_oidc_configuration_keeps_the_exact_issuer_identifier() {
        for issuer in [
            "https://issuer.example",
            "https://issuer.example/",
            "https://issuer.example/tenant",
        ] {
            let configuration = ServiceConfiguration::new(
                Url::parse("https://issuer.example/authorize").unwrap(),
                Url::parse("https://issuer.example/token").unwrap(),
            )
            .unwrap();
            let configuration = add_operation_endpoints(
                ConfigurationKind::Oidc,
                ConfigurationSource::Explicit,
                EndpointSelection {
                    issuer: Some(issuer),
                    authorization_endpoint: Some("https://issuer.example/authorize"),
                    token_endpoint: Some("https://issuer.example/token"),
                    jwks_uri: Some("https://issuer.example/keys"),
                    named_endpoint: None,
                    trusted_audiences: &[],
                },
                configuration,
            )
            .unwrap();
            assert_eq!(configuration.issuer(), Some(issuer));
        }
    }

    #[test]
    fn oidc_configuration_applies_trusted_audiences_and_keeps_the_default_without_them() {
        fn selection<'a>(trusted_audiences: &'a [String]) -> EndpointSelection<'a> {
            EndpointSelection {
                issuer: Some("https://issuer.example"),
                authorization_endpoint: Some("https://issuer.example/authorize"),
                token_endpoint: Some("https://issuer.example/token"),
                jwks_uri: Some("https://issuer.example/keys"),
                named_endpoint: None,
                trusted_audiences,
            }
        }
        let base = || {
            ServiceConfiguration::new(
                Url::parse("https://issuer.example/authorize").unwrap(),
                Url::parse("https://issuer.example/token").unwrap(),
            )
            .unwrap()
        };

        let configuration = add_operation_endpoints(
            ConfigurationKind::Oidc,
            ConfigurationSource::Explicit,
            selection(&[]),
            base(),
        )
        .unwrap();
        assert!(configuration.trusted_audiences().is_empty());

        let trusted = ["https://trusted.example".to_owned()];
        let configuration = add_operation_endpoints(
            ConfigurationKind::Oidc,
            ConfigurationSource::Explicit,
            selection(&trusted),
            base(),
        )
        .unwrap();
        assert_eq!(
            configuration.trusted_audiences(),
            &std::collections::BTreeSet::from(trusted)
        );
    }

    #[tokio::test]
    async fn discovered_issuer_identifier_is_kept_exactly_for_token_validation() {
        use http::{HeaderMap, StatusCode};

        use crate::id_token::tests::{jwks, ScriptedTransport, TestKey};
        use crate::HttpResponse;

        const ISSUER: &str = "https://idp.example";
        const SLASH_VARIANT: &str = "https://idp.example/";

        fn ok(body: serde_json::Value) -> crate::Result<HttpResponse> {
            Ok(HttpResponse {
                status: StatusCode::OK,
                headers: HeaderMap::new(),
                body: serde_json::to_vec(&body).unwrap(),
            })
        }

        // Discovery goes through the same configuration path as the Windows
        // operations, with a controlled transport instead of HTTPS.
        async fn discover(
            metadata_issuer: &str,
        ) -> std::result::Result<ServiceConfiguration, WindowsOperationError> {
            let transport = ScriptedTransport::new(
                vec![ok(serde_json::json!({
                    "issuer": metadata_issuer,
                    "authorization_endpoint": "https://idp.example/authorize",
                    "token_endpoint": "https://idp.example/token",
                    "jwks_uri": "https://idp.example/keys",
                }))],
                false,
            );
            build_configuration(
                ConfigurationKind::Oidc,
                EndpointSelection {
                    issuer: Some(ISSUER),
                    authorization_endpoint: None,
                    token_endpoint: None,
                    jwks_uri: None,
                    named_endpoint: None,
                    trusted_audiences: &[],
                },
                &transport,
                &CancellationHandle::new(),
            )
            .await
        }

        assert!(matches!(
            discover(SLASH_VARIANT).await,
            Err(WindowsOperationError::Core(
                AuthError::InvalidDiscoveryMetadata(_)
            ))
        ));
        let configuration = discover(ISSUER).await.unwrap();
        assert_eq!(configuration.issuer(), Some(ISSUER));

        let key = TestKey::rs256();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let id_token = |iss: &str, nonce: Option<&str>| {
            let mut claims = serde_json::json!({
                "iss": iss,
                "sub": "user-123",
                "aud": "windows-client",
                "exp": now + 300,
                "iat": now,
            });
            if let Some(nonce) = nonce {
                claims["nonce"] = nonce.into();
            }
            key.sign(claims)
        };
        let token_response = |id_token: String| {
            ok(serde_json::json!({
                "access_token": "access",
                "token_type": "Bearer",
                "refresh_token": "refresh",
                "id_token": id_token,
            }))
        };

        // The steps `authorize_with_browser` runs after building the
        // configuration.
        let mut accepted_state = None;
        for (iss, accepted) in [(ISSUER, true), (SLASH_VARIANT, false)] {
            let session = AuthorizationRequest::new(
                configuration.clone(),
                "windows-client",
                Url::parse("com.example.app:/oauth2redirect").unwrap(),
                vec!["openid".to_owned()],
            )
            .unwrap()
            .begin()
            .unwrap();
            let state = session
                .authorization_url()
                .query_pairs()
                .find_map(|(name, value)| (name == "state").then_some(value.into_owned()))
                .unwrap();
            let response = session
                .parse_redirect(
                    &Url::parse(&format!(
                        "com.example.app:/oauth2redirect?code=code&state={state}"
                    ))
                    .unwrap(),
                )
                .unwrap();
            let transport = ScriptedTransport::new(
                vec![
                    token_response(id_token(iss, session.nonce())),
                    ok(jwks(&[&key])),
                ],
                false,
            );
            let result = session
                .exchange_code(&transport, &response, CancellationHandle::new())
                .await;
            if accepted {
                accepted_state = Some(session.authentication_state(result.unwrap()).unwrap());
            } else {
                assert!(
                    matches!(
                        result,
                        Err(AuthError::InvalidIdToken(message))
                            if message == "signature or required claims are invalid"
                    ),
                    "code exchange accepted iss {iss} for issuer {ISSUER}"
                );
            }
        }

        // The refresh `refresh_with_windows_request` runs after building the
        // configuration.
        let mut state = accepted_state.unwrap();
        for (iss, accepted) in [(ISSUER, true), (SLASH_VARIANT, false)] {
            let before = serde_json::to_string(&state).unwrap();
            let transport = ScriptedTransport::new(
                vec![token_response(id_token(iss, None)), ok(jwks(&[&key]))],
                false,
            );
            let result = state
                .refresh_with_additional_parameters(
                    &configuration,
                    "windows-client",
                    &BTreeMap::new(),
                    &transport,
                    CancellationHandle::new(),
                )
                .await;
            if accepted {
                result.unwrap();
            } else {
                assert!(
                    matches!(
                        result,
                        Err(AuthError::InvalidIdToken(message))
                            if message == "signature or required claims are invalid"
                    ),
                    "refresh accepted iss {iss} for issuer {ISSUER}"
                );
                assert_eq!(serde_json::to_string(&state).unwrap(), before);
            }
        }
    }

    #[test]
    fn id_token_claims_json_reads_current_and_earlier_saved_state() {
        use crate::id_token::tests::TestKey;

        let key = TestKey::rs256();
        let id_token = key.sign(serde_json::json!({
            "iss": "https://idp.example",
            "sub": "user-123",
            "aud": "windows-client",
            "exp": 2_000,
            "iat": 1_000,
            "acr": "urn:example:loa:2",
            "email": "user@example.com",
        }));
        let expected = serde_json::json!({
            "iss": "https://idp.example",
            "sub": "user-123",
            "aud": ["windows-client"],
            "exp": 2_000,
            "iat": 1_000,
            "acr": "urn:example:loa:2",
            "additional_claims": {"email": "user@example.com"},
        });

        // State saved before the claims were recorded.
        let earlier = serde_json::json!({
            "token_response": {
                "access_token": "access",
                "token_type": "Bearer",
                "id_token": id_token,
            },
            "expires_at": null,
        });
        let claims = id_token_claims_json(&earlier.to_string()).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&claims).unwrap(),
            expected
        );

        // State returned by authorize or refresh carries the claims.
        let current: AuthenticationState = serde_json::from_value(earlier).unwrap();
        let current = serde_json::to_string(&current).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&current).unwrap()["id_token_claims"],
            expected
        );
        let claims = id_token_claims_json(&current).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&claims).unwrap(),
            expected
        );

        let without_id_token = serde_json::json!({
            "token_response": {"access_token": "access", "token_type": "Bearer"},
            "expires_at": null,
        });
        assert_eq!(
            id_token_claims_json(&without_id_token.to_string()).unwrap(),
            "null"
        );
        assert!(id_token_claims_json("{}").is_err());
    }

    #[tokio::test]
    async fn end_session_requires_configured_endpoint_with_explicit_endpoints() {
        let request = WindowsEndSessionRequest {
            issuer: None,
            authorization_endpoint: Some("https://issuer.example/authorize".to_owned()),
            token_endpoint: Some("https://issuer.example/token".to_owned()),
            end_session_endpoint: None,
            client_id: "native-client".to_owned(),
            id_token_hint: None,
            logout_hint: None,
            ui_locales: None,
            post_logout_redirect_uri: None,
        };

        assert!(matches!(
            end_session_with_browser(request, CancellationHandle::new(), |_| Ok::<
                (),
                WindowsOperationError,
            >(()))
            .await,
            Err(WindowsOperationError::InvalidEndpoint)
        ));
    }

    async fn send_request(port: u16, target: &str) -> String {
        let mut stream = TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        stream
            .write_all(
                format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes(),
            )
            .await
            .unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();
        String::from_utf8(response).unwrap()
    }

    async fn send_request_v6(port: u16, target: &str) -> String {
        let mut stream = TcpStream::connect(SocketAddrV6::new(Ipv6Addr::LOCALHOST, port, 0, 0))
            .await
            .unwrap();
        stream
            .write_all(format!("GET {target} HTTP/1.1\r\nHost: [::1]:{port}\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();
        String::from_utf8(response).unwrap()
    }

    async fn read_http_request(stream: &mut TcpStream) -> Vec<u8> {
        let mut request = Vec::new();
        let mut chunk = [0; 1024];
        loop {
            let read = stream.read(&mut chunk).await.unwrap();
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);
            if request.windows(4).any(|window| window == b"\r\n\r\n") {
                let headers_end = request
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                    .unwrap()
                    + 4;
                let headers = String::from_utf8_lossy(&request[..headers_end]);
                let content_length = headers
                    .lines()
                    .find_map(|line| {
                        line.split_once(':').and_then(|(name, value)| {
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().ok())
                                .flatten()
                        })
                    })
                    .unwrap_or(0);
                if request.len() >= headers_end + content_length {
                    break;
                }
            }
        }
        request
    }

    async fn write_http_response(stream: &mut TcpStream, body: &str) {
        stream
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
    }

    /// The request's `trusted_audiences` must become the configuration's
    /// trusted list through the same `build_configuration` call that
    /// `authorize_with_browser` makes, so the code exchange applies the
    /// host's audience-trust policy.
    ///
    /// A full operation flow cannot exercise a signed ID Token from a local
    /// test provider: the configuration requires an HTTPS-only issuer and
    /// JWKS endpoint, validation fetches the JWKS before applying the
    /// audience check, and the operation owns its reqwest client, which
    /// trusts only the bundled root CAs. The core covers the complete
    /// policy with signed tokens, trust entry present and omitted, in the
    /// `authorization::session` and `authorization::state` tests.
    #[tokio::test]
    async fn authorize_applies_the_requests_trusted_audiences_to_the_configuration() {
        fn request(trusted_audiences: Vec<String>) -> WindowsAuthorizationRequest {
            WindowsAuthorizationRequest {
                issuer: Some("https://issuer.example".to_owned()),
                authorization_endpoint: Some("https://issuer.example/authorize".to_owned()),
                token_endpoint: Some("https://issuer.example/token".to_owned()),
                jwks_uri: Some("https://issuer.example/keys".to_owned()),
                client_id: "windows-client".to_owned(),
                redirect_uri: "http://127.0.0.1/oauth/callback".to_owned(),
                scopes: vec!["openid".to_owned()],
                max_age_seconds: None,
                additional_parameters: Vec::new(),
                additional_token_parameters: Vec::new(),
                trusted_audiences,
                authorization_response_iss_required: false,
            }
        }

        let transport = ScriptedTransport::new(Vec::new(), false);
        let cancellation = CancellationHandle::new();

        // A configured additional audience becomes the configuration's
        // trusted list, so the exchange applies the host's trust policy.
        let with_audience = request(vec!["https://trusted.example".to_owned()]);
        let configuration = build_configuration(
            ConfigurationKind::Oidc,
            authorization_endpoints(&with_audience),
            &transport,
            &cancellation,
        )
        .await
        .unwrap();
        assert_eq!(
            configuration.trusted_audiences(),
            &BTreeSet::from(["https://trusted.example".to_owned()])
        );

        // An omitted list reaches the configuration empty: the strict
        // default that rejects every additional audience.
        let without_audiences = request(Vec::new());
        let configuration = build_configuration(
            ConfigurationKind::Oidc,
            authorization_endpoints(&without_audiences),
            &transport,
            &cancellation,
        )
        .await
        .unwrap();
        assert!(configuration.trusted_audiences().is_empty());
    }

    /// The request's `trusted_audiences` must become the configuration's
    /// trusted list through the same `build_configuration` call that
    /// `refresh_with_windows_request` makes, so the refreshed ID Token is
    /// validated against the host's audience-trust policy.
    ///
    /// A full operation flow cannot exercise a signed ID Token from a local
    /// test provider: the configuration requires an HTTPS-only issuer and
    /// JWKS endpoint, validation fetches the JWKS before applying the
    /// audience check, and the operation owns its reqwest client, which
    /// trusts only the bundled root CAs. The core covers the complete
    /// policy with signed tokens, trust entry present and omitted, in the
    /// `authorization::state` refresh tests.
    #[tokio::test]
    async fn refresh_applies_the_requests_trusted_audiences_to_the_configuration() {
        fn request(trusted_audiences: Vec<String>) -> WindowsRefreshRequest {
            WindowsRefreshRequest {
                issuer: Some("https://issuer.example".to_owned()),
                authorization_endpoint: Some("https://issuer.example/authorize".to_owned()),
                token_endpoint: Some("https://issuer.example/token".to_owned()),
                jwks_uri: Some("https://issuer.example/keys".to_owned()),
                client_id: "windows-client".to_owned(),
                state: AuthenticationState::new(TokenResponse {
                    access_token: "access".to_owned(),
                    token_type: "Bearer".to_owned(),
                    expires_in: None,
                    refresh_token: Some("refresh-token".to_owned()),
                    scope: None,
                    id_token: None,
                    additional_parameters: BTreeMap::new(),
                })
                .unwrap(),
                additional_parameters: Vec::new(),
                trusted_audiences,
            }
        }

        let transport = ScriptedTransport::new(Vec::new(), false);
        let cancellation = CancellationHandle::new();

        // A configured additional audience becomes the configuration's
        // trusted list, so the refresh applies the host's trust policy.
        let with_audience = request(vec!["https://trusted.example".to_owned()]);
        let configuration = build_configuration(
            ConfigurationKind::Oidc,
            refresh_endpoints(&with_audience),
            &transport,
            &cancellation,
        )
        .await
        .unwrap();
        assert_eq!(
            configuration.trusted_audiences(),
            &BTreeSet::from(["https://trusted.example".to_owned()])
        );

        // An omitted list reaches the configuration empty: the strict
        // default that rejects every additional audience.
        let without_audiences = request(Vec::new());
        let configuration = build_configuration(
            ConfigurationKind::Oidc,
            refresh_endpoints(&without_audiences),
            &transport,
            &cancellation,
        )
        .await
        .unwrap();
        assert!(configuration.trusted_audiences().is_empty());
    }

    /// `authorize_with_browser` itself, not only its configuration helper,
    /// must forward the request's trusted audiences. A whitespace-only entry
    /// is rejected while building the configuration, before the browser is
    /// opened or any network request is made; dropping the list at the
    /// operation entry would reach the browser instead and fail the test.
    #[tokio::test]
    async fn authorize_with_browser_rejects_a_whitespace_only_trusted_audience() {
        let request = WindowsAuthorizationRequest {
            issuer: None,
            authorization_endpoint: Some("http://127.0.0.1:9/authorize".to_owned()),
            token_endpoint: Some("http://127.0.0.1:9/token".to_owned()),
            jwks_uri: None,
            client_id: "windows-client".to_owned(),
            redirect_uri: "http://127.0.0.1/oauth/callback".to_owned(),
            scopes: vec!["profile".to_owned()],
            max_age_seconds: None,
            additional_parameters: Vec::new(),
            additional_token_parameters: Vec::new(),
            trusted_audiences: vec!["  ".to_owned()],
            authorization_response_iss_required: false,
        };

        let result = authorize_with_browser(request, CancellationHandle::new(), |_| {
            panic!("the browser must not open when the trusted audience is invalid")
        })
        .await;

        assert!(matches!(
            result,
            Err(WindowsOperationError::Core(AuthError::InvalidInput(
                "trusted audiences must not be empty or whitespace-only"
            )))
        ));
    }

    /// `refresh_with_windows_request` itself, not only its configuration
    /// helper, must forward the request's trusted audiences. A whitespace-only
    /// entry is rejected while building the configuration, before any network
    /// request; dropping the list at the operation entry would attempt the
    /// refresh instead and fail the test.
    #[tokio::test]
    async fn refresh_with_windows_request_rejects_a_whitespace_only_trusted_audience() {
        let request = WindowsRefreshRequest {
            issuer: None,
            authorization_endpoint: Some("http://127.0.0.1:9/authorize".to_owned()),
            token_endpoint: Some("http://127.0.0.1:9/token".to_owned()),
            jwks_uri: None,
            client_id: "windows-client".to_owned(),
            state: AuthenticationState::new(TokenResponse {
                access_token: "access".to_owned(),
                token_type: "Bearer".to_owned(),
                expires_in: None,
                refresh_token: Some("refresh-token".to_owned()),
                scope: None,
                id_token: None,
                additional_parameters: BTreeMap::new(),
            })
            .unwrap(),
            additional_parameters: Vec::new(),
            trusted_audiences: vec!["\t".to_owned()],
        };

        let result = refresh_with_windows_request(request, CancellationHandle::new()).await;

        assert!(matches!(
            result,
            Err(WindowsOperationError::Core(AuthError::InvalidInput(
                "trusted audiences must not be empty or whitespace-only"
            )))
        ));
    }
}
