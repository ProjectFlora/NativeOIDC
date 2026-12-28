use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use http::{header, HeaderMap, HeaderValue, Method};
use jsonwebtoken::{
    decode, decode_header,
    jwk::{
        AlgorithmParameters, EllipticCurve, Jwk, JwkSet, KeyAlgorithm, KeyOperations, PublicKeyUse,
    },
    Algorithm, DecodingKey, Validation,
};
use serde::{
    de::{self, DeserializeOwned, IgnoredAny, MapAccess},
    Deserialize, Deserializer, Serialize,
};
use serde_json::{value::RawValue, Value};
use url::Url;

use crate::{AuthError, CancellationHandle, HttpRequest, HttpTransport, Result};

const JWKS_CACHE_MAX_AGE: Duration = Duration::from_secs(300);
const CLOCK_SKEW_LEEWAY_SECONDS: u64 = 60;
// RFC 7518 section 3.3: RS256 keys must be at least 2048 bits. The RustCrypto
// verifier accepts moduli from 1024 bits, so the minimum is enforced here.
const MIN_RSA_MODULUS_BITS: usize = 2048;

#[derive(Clone, Default)]
pub(crate) struct JwksCache(Arc<JwksCacheState>);

#[derive(Default)]
struct JwksCacheState {
    value: Mutex<Option<Arc<CachedJwks>>>,
    fetch: tokio::sync::Mutex<()>,
}

pub(crate) struct IdTokenValidation<'a> {
    pub(crate) token: &'a str,
    pub(crate) issuer: &'a str,
    pub(crate) jwks_uri: &'a Url,
    pub(crate) client_id: &'a str,
    pub(crate) expected_nonce: Option<&'a str>,
    pub(crate) require_nonce: bool,
    pub(crate) trusted_audiences: &'a BTreeSet<String>,
    /// Keys from [`preload_jwks`], used without consulting the cache when
    /// they include the token's signing key.
    pub(crate) preloaded_jwks: Option<&'a CachedJwks>,
}

pub(crate) struct CachedJwks {
    expires_at: Instant,
    jwks: JwkSet,
}

impl JwksCache {
    fn get(&self) -> Result<Option<Arc<CachedJwks>>> {
        let cached = self
            .0
            .value
            .lock()
            .map_err(|_| AuthError::InvalidJwks("JWKS cache is unavailable"))?;
        Ok(cached
            .as_ref()
            .filter(|cached| cached.expires_at > Instant::now())
            .cloned())
    }

    fn store(&self, jwks: JwkSet, max_age: Duration) -> Result<Arc<CachedJwks>> {
        let value = Arc::new(CachedJwks {
            expires_at: Instant::now() + max_age,
            jwks,
        });
        let mut cached = self
            .0
            .value
            .lock()
            .map_err(|_| AuthError::InvalidJwks("JWKS cache is unavailable"))?;
        *cached = (!max_age.is_zero()).then(|| value.clone());
        Ok(value)
    }
}

#[derive(Deserialize)]
struct JwtClaims {
    iss: String,
    sub: String,
    aud: Audience,
    exp: u64,
    iat: u64,
    nbf: Option<u64>,
    nonce: Option<String>,
    azp: Option<String>,
    auth_time: Option<u64>,
    // A present acr must be a string and a present amr an array of strings
    // (OIDC Core §2), so an explicit null is rejected rather than read as
    // absent.
    #[serde(default, deserialize_with = "present")]
    acr: Option<String>,
    #[serde(default, deserialize_with = "present")]
    amr: Option<Vec<String>>,
}

/// Deserializes a member that, when present, must hold a `T`. Absence is
/// handled by `#[serde(default)]`; an explicit JSON null is an error.
fn present<'de, D, T>(deserializer: D) -> std::result::Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// Claims that [`IdTokenClaims`] keeps in named fields rather than in
/// [`IdTokenClaims::additional_claims`].
const NAMED_CLAIMS: [&str; 9] = [
    "iss",
    "sub",
    "aud",
    "exp",
    "iat",
    "auth_time",
    "acr",
    "amr",
    "azp",
];

/// Claims of the ID Token that this library validated, kept in
/// [`AuthenticationState`](crate::AuthenticationState).
///
/// The end user is identified by `iss` and `sub` together: `sub` is unique
/// only within its issuer (OpenID Connect Core §2). A host that calls the
/// UserInfo endpoint must check that the UserInfo `sub` equals this `sub`
/// (Core §5.3.2).
///
/// The library exposes the validated `acr` claim but does not enforce or
/// compare it: `acr_values` in the authorization request is a voluntary
/// request, and the value formats are provider-specific, so only the host can
/// decide what an `acr` value means. A requested `max_age`, in contrast, is
/// enforced on code exchange against the `auth_time` claim.
///
/// After a refresh that returns an ID Token, `exp`, `iat`, and
/// `additional_claims` come from the new ID Token. `auth_time` stays the
/// original value, and `acr`, `amr`, and `azp` keep the original values when
/// the new ID Token omits them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct IdTokenClaims {
    /// Issuer identifier, compared exactly with the configured issuer.
    pub iss: String,
    /// Subject identifier, unique within `iss`.
    pub sub: String,
    /// Audiences, sorted and de-duplicated, so `"x"` and `["x"]` compare equal.
    pub aud: Vec<String>,
    /// Expiration time of the ID Token, in seconds since the Unix epoch.
    pub exp: u64,
    /// Time the ID Token was issued, in seconds since the Unix epoch.
    pub iat: u64,
    /// Time of the end-user authentication, in seconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_time: Option<u64>,
    /// Authentication Context Class Reference. Exposed as claimed by the
    /// provider; the library does not compare it with a requested `acr`
    /// (the value formats are provider-specific).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acr: Option<String>,
    /// Authentication Methods References.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amr: Option<Vec<String>>,
    /// Authorized party, the client ID when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub azp: Option<String>,
    /// Every other claim of the ID Token, such as `nonce`, `email`, or
    /// provider-specific claims, as JSON values.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub additional_claims: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct StoredIdTokenClaims {
    iss: String,
    sub: String,
    aud: Audience,
    exp: u64,
    iat: u64,
    azp: Option<String>,
}

/// The `auth_time`, `acr`, and `amr` claims of a stored ID Token, read
/// separately from [`StoredIdTokenClaims`]. Versions up to 0.9.0 did not check
/// these claims, so a stored ID Token may carry a value of another type, a
/// value nested too deeply to read as a [`Value`], or the claim more than
/// once. Each claim is read from its raw JSON on its own, and any of these is
/// read as absent instead of discarding the other claims.
#[derive(Default)]
struct StoredAuthenticationClaims {
    auth_time: Option<u64>,
    acr: Option<String>,
    amr: Option<Vec<String>>,
}

impl<'de> Deserialize<'de> for StoredAuthenticationClaims {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct Visitor;

        impl<'de> de::Visitor<'de> for Visitor {
            type Value = StoredAuthenticationClaims;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<StoredAuthenticationClaims, A::Error> {
                let mut auth_time = Vec::new();
                let mut acr = Vec::new();
                let mut amr = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "auth_time" => auth_time.push(map.next_value::<Box<RawValue>>()?),
                        "acr" => acr.push(map.next_value::<Box<RawValue>>()?),
                        "amr" => amr.push(map.next_value::<Box<RawValue>>()?),
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(StoredAuthenticationClaims {
                    auth_time: single_value(auth_time),
                    acr: single_value(acr),
                    amr: single_value(amr),
                })
            }
        }

        deserializer.deserialize_map(Visitor)
    }
}

/// Reads a claim that appeared exactly once as `T`, or `None` when it
/// appeared more than once or its value cannot be read as `T`.
fn single_value<T: DeserializeOwned>(values: Vec<Box<RawValue>>) -> Option<T> {
    match values.as_slice() {
        [value] => serde_json::from_str(value.get()).ok(),
        _ => None,
    }
}

/// Decodes the payload segment of a compact JWT.
fn jwt_payload(token: &str) -> Option<Vec<u8>> {
    let mut segments = token.split('.');
    let (Some(_), Some(payload), Some(_), None) = (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) else {
        return None;
    };
    URL_SAFE_NO_PAD.decode(payload).ok()
}

/// Returns the claims of a JWT payload other than [`NAMED_CLAIMS`].
///
/// Each claim is read on its own, so that a claim whose value cannot be read
/// as a [`Value`] does not hide the others: its entry is `None`. serde_json
/// skips any well-formed value, but reads one into a [`Value`] only when it
/// is nested at most 127 levels deep and holds no number out of range.
fn additional_claims(payload: &[u8]) -> Option<BTreeMap<String, Option<Value>>> {
    let claims: BTreeMap<String, Box<RawValue>> = serde_json::from_slice(payload).ok()?;
    Some(
        claims
            .into_iter()
            .filter(|(name, _)| !NAMED_CLAIMS.contains(&name.as_str()))
            .map(|(name, value)| (name, serde_json::from_str(value.get()).ok()))
            .collect(),
    )
}

/// The most arrays and objects nested in one additional claim value.
///
/// serde_json reads at most 127 nested arrays and objects. Saved
/// [`AuthenticationState`](crate::AuthenticationState) holds each additional
/// claim three levels deep (the state, `id_token_claims`, and
/// `additional_claims`), two levels deeper than the ID Token payload does, so
/// a claim that the payload can hold may make the saved state unreadable.
/// Claims nested deeper than this are not accepted.
pub(crate) const MAX_ADDITIONAL_CLAIM_DEPTH: usize = 124;

/// Whether an additional claim stays readable in saved state.
fn claim_fits_saved_state(value: &Value) -> bool {
    json_depth(value) <= MAX_ADDITIONAL_CLAIM_DEPTH
}

/// The number of arrays and objects nested in `value`, 0 for a scalar. The
/// recursion is bounded because serde_json limits the nesting it reads.
fn json_depth(value: &Value) -> usize {
    match value {
        Value::Array(values) => 1 + values.iter().map(json_depth).max().unwrap_or(0),
        Value::Object(members) => 1 + members.values().map(json_depth).max().unwrap_or(0),
        _ => 0,
    }
}

fn audiences(aud: Audience) -> Vec<String> {
    let mut aud = match aud {
        Audience::Single(audience) => vec![audience],
        Audience::Multiple(audiences) => audiences,
    };
    aud.sort();
    aud.dedup();
    aud
}

impl IdTokenClaims {
    /// Reads the claims of an ID Token that this library already validated,
    /// such as the one kept in authentication state. The signature is not
    /// checked again. Returns `None` when the value is not a readable JWT.
    ///
    /// Earlier versions accepted additional claims nested too deeply to keep
    /// in saved state (see [`MAX_ADDITIONAL_CLAIM_DEPTH`]), or even to read
    /// as a [`Value`]. Such claims are left out, so that the identity and
    /// authentication claims, which refresh compares, are still kept.
    pub(crate) fn read_stored(token: &str) -> Option<Self> {
        let payload = jwt_payload(token)?;
        let claims: StoredIdTokenClaims = serde_json::from_slice(&payload).ok()?;
        let authentication =
            serde_json::from_slice::<StoredAuthenticationClaims>(&payload).unwrap_or_default();
        Some(Self {
            iss: claims.iss,
            sub: claims.sub,
            aud: audiences(claims.aud),
            exp: claims.exp,
            iat: claims.iat,
            auth_time: authentication.auth_time,
            acr: authentication.acr,
            amr: authentication.amr,
            azp: claims.azp,
            additional_claims: additional_claims(&payload)?
                .into_iter()
                .filter_map(|(name, value)| Some((name, value.filter(claim_fits_saved_state)?)))
                .collect(),
        })
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    Single(String),
    Multiple(Vec<String>),
}

pub(crate) async fn validate_id_token(
    validation: IdTokenValidation<'_>,
    jwks_cache: &JwksCache,
    transport: &dyn HttpTransport,
    cancellation: CancellationHandle,
) -> Result<IdTokenClaims> {
    validate_id_token_with_clock(validation, jwks_cache, transport, cancellation, || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .map_err(|_| AuthError::Clock)
    })
    .await
}

/// Validates `id_token` when the token response contains one, and returns its
/// claims.
///
/// A present ID Token requires both the OIDC issuer and the JWKS endpoint.
/// The token's `aud` must contain the client ID, and every other audience
/// must be in `trusted_audiences` (OpenID Connect Core §3.1.3.7 item 3); a
/// present `azp` must equal the client ID.
///
/// `preloaded_jwks` is the result of [`preload_jwks`] for the same
/// `jwks_uri`, if the caller loaded the keys before the token request.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn validate_id_token_if_present(
    id_token: Option<&str>,
    issuer: Option<&str>,
    jwks_uri: Option<&Url>,
    client_id: &str,
    expected_nonce: Option<&str>,
    require_nonce: bool,
    trusted_audiences: &BTreeSet<String>,
    preloaded_jwks: Option<&CachedJwks>,
    jwks_cache: &JwksCache,
    transport: &dyn HttpTransport,
    cancellation: CancellationHandle,
) -> Result<Option<IdTokenClaims>> {
    let Some(id_token) = id_token else {
        return Ok(None);
    };
    let issuer = issuer.ok_or(AuthError::InvalidInput(
        "OIDC issuer is required to validate ID Tokens",
    ))?;
    let jwks_uri = jwks_uri.ok_or(AuthError::InvalidInput(
        "JWKS endpoint is required to validate ID Tokens",
    ))?;
    validate_id_token(
        IdTokenValidation {
            token: id_token,
            issuer,
            jwks_uri,
            client_id,
            expected_nonce,
            require_nonce,
            trusted_audiences,
            preloaded_jwks,
        },
        jwks_cache,
        transport,
        cancellation,
    )
    .await
    .map(Some)
}

/// Checks a validated ID Token's `auth_time` claim against a requested
/// `max_age`, in seconds since the Unix epoch.
///
/// When the host sets `max_age`, the returned ID Token must contain an
/// `auth_time` claim, and that claim must show the end-user was authenticated
/// within `max_age` seconds, plus the library's clock-skew leeway. A token
/// response without an ID Token, or an ID Token without an `auth_time` claim,
/// is rejected.
pub(crate) fn auth_time_within_max_age(
    claims: Option<&IdTokenClaims>,
    max_age: u64,
    now: u64,
) -> Result<()> {
    let claims = claims.ok_or(AuthError::InvalidIdToken(
        "max_age was requested but the token response has no ID Token",
    ))?;
    let auth_time = claims.auth_time.ok_or(AuthError::InvalidIdToken(
        "ID Token is missing the auth_time claim",
    ))?;
    if auth_time
        .saturating_add(max_age)
        .saturating_add(CLOCK_SKEW_LEEWAY_SECONDS)
        < now
    {
        return Err(AuthError::InvalidIdToken("ID Token's auth_time is too old"));
    }
    Ok(())
}

// Read the clock after signature verification and any JWKS fetch. Keeping the
// clock injectable lets tests exercise the complete validation path without sleep.
async fn validate_id_token_with_clock(
    validation: IdTokenValidation<'_>,
    jwks_cache: &JwksCache,
    transport: &dyn HttpTransport,
    cancellation: CancellationHandle,
    clock: impl FnOnce() -> Result<u64>,
) -> Result<IdTokenClaims> {
    let IdTokenValidation {
        token,
        issuer,
        jwks_uri,
        client_id,
        expected_nonce,
        require_nonce,
        trusted_audiences,
        preloaded_jwks,
    } = validation;
    let header = decode_header(token)
        .map_err(|_| AuthError::InvalidIdToken("JWT header is malformed or unsupported"))?;
    if header.jku.is_some() || header.jwk.is_some() {
        return Err(AuthError::InvalidIdToken(
            "JWT must not supply its own verification key",
        ));
    }
    let encoded_header = token
        .split('.')
        .next()
        .ok_or(AuthError::InvalidIdToken("JWT header is malformed"))?;
    let header_json = URL_SAFE_NO_PAD
        .decode(encoded_header)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .ok_or(AuthError::InvalidIdToken("JWT header is malformed"))?;
    if header_json.get("crit").is_some() {
        return Err(AuthError::InvalidIdToken(
            "JWT uses unsupported critical header parameters",
        ));
    }

    let algorithm = match header.alg {
        Algorithm::RS256 | Algorithm::ES256 => header.alg,
        _ => {
            return Err(AuthError::InvalidIdToken(
                "JWT signing algorithm is not allowed",
            ))
        }
    };

    if cancellation.is_cancelled() {
        return Err(AuthError::Cancelled);
    }
    let kid = header.kid.as_deref();
    let loaded;
    let keys = match preloaded_jwks.filter(|keys| may_verify(&keys.jwks, kid, algorithm)) {
        Some(keys) => keys,
        None => {
            loaded = load_jwks(
                jwks_uri,
                jwks_cache,
                transport,
                cancellation,
                kid,
                algorithm,
            )
            .await?;
            &*loaded
        }
    };
    let jwk = find_jwk(&keys.jwks, kid, algorithm);
    let jwk = jwk.ok_or(AuthError::InvalidIdToken(
        "no matching trusted signing key was found",
    ))?;
    if let AlgorithmParameters::RSA(parameters) = &jwk.algorithm {
        let bits = rsa_modulus_bits(&parameters.n).ok_or(AuthError::InvalidJwks(
            "signing key is malformed or unsupported",
        ))?;
        if bits < MIN_RSA_MODULUS_BITS {
            return Err(AuthError::InvalidJwks(
                "RSA signing key is shorter than 2048 bits",
            ));
        }
    }
    let decoding_key = DecodingKey::from_jwk(jwk)
        .map_err(|_| AuthError::InvalidJwks("signing key is malformed or unsupported"))?;

    let mut validation = Validation::new(algorithm);
    validation.set_issuer(&[issuer]);
    validation.set_audience(&[client_id]);
    validation.set_required_spec_claims(&["iss", "aud", "exp", "sub"]);
    validation.algorithms = vec![algorithm];
    // Validate all time claims below against one clock reading. The JWT library
    // still verifies the signature, algorithm, issuer, audience and required claims.
    validation.validate_exp = false;
    validation.validate_nbf = false;
    let claims = decode::<JwtClaims>(token, &decoding_key, &validation)
        .map_err(|_| AuthError::InvalidIdToken("signature or required claims are invalid"))?
        .claims;

    let aud = audiences(claims.aud);
    if claims.iss != issuer || !aud.iter().any(|audience| audience == client_id) {
        return Err(AuthError::InvalidIdToken(
            "issuer or audience does not match the request",
        ));
    }
    if claims.sub.trim().is_empty() {
        return Err(AuthError::InvalidIdToken("subject must not be empty"));
    }
    // OpenID Connect Core §3.1.3.7 item 3: reject the token when it contains
    // additional audiences not trusted by the client. The client ID itself is
    // always trusted; every other audience must be listed in the configuration
    // (product decision, ROADMAP).
    if !aud
        .iter()
        .all(|audience| audience == client_id || trusted_audiences.contains(audience))
    {
        return Err(AuthError::InvalidIdToken(
            "ID Token contains an untrusted audience",
        ));
    }
    if claims
        .azp
        .as_deref()
        .is_some_and(|authorized_party| authorized_party != client_id)
    {
        return Err(AuthError::InvalidIdToken(
            "authorized party does not match the client",
        ));
    }
    if let Some(expected_nonce) = expected_nonce {
        if claims
            .nonce
            .as_deref()
            .is_some_and(|nonce| nonce != expected_nonce)
            || (require_nonce && claims.nonce.is_none())
        {
            return Err(AuthError::InvalidIdToken(
                "nonce does not match the request",
            ));
        }
    }

    let now = clock()?;
    if claims.iat > now.saturating_add(CLOCK_SKEW_LEEWAY_SECONDS) {
        return Err(AuthError::InvalidIdToken("issued-at time is in the future"));
    }
    if claims.exp.saturating_add(CLOCK_SKEW_LEEWAY_SECONDS) < now {
        return Err(AuthError::InvalidIdToken("ID Token has expired"));
    }
    if claims
        .nbf
        .is_some_and(|nbf| nbf > now.saturating_add(CLOCK_SKEW_LEEWAY_SECONDS))
    {
        return Err(AuthError::InvalidIdToken("ID Token is not yet valid"));
    }
    let additional_claims = jwt_payload(token)
        .as_deref()
        .and_then(additional_claims)
        .and_then(|claims| {
            claims
                .into_iter()
                .map(|(name, value)| Some((name, value?)))
                .collect::<Option<BTreeMap<_, _>>>()
        })
        .ok_or(AuthError::InvalidIdToken(
            "signature or required claims are invalid",
        ))?;
    if !additional_claims.values().all(claim_fits_saved_state) {
        return Err(AuthError::InvalidIdToken(
            "ID Token claims are nested too deeply",
        ));
    }
    Ok(IdTokenClaims {
        iss: claims.iss,
        sub: claims.sub,
        aud,
        exp: claims.exp,
        iat: claims.iat,
        auth_time: claims.auth_time,
        acr: claims.acr,
        amr: claims.amr,
        azp: claims.azp,
        additional_claims,
    })
}

/// Loads the keys before a request that cannot be repeated, such as a refresh
/// that consumes the refresh token, so that a JWKS failure is found first.
///
/// Pass the result to the validation. The cache alone does not keep it: a
/// response may not be cacheable, and a cached set can expire meanwhile.
pub(crate) async fn preload_jwks(
    jwks_uri: &Url,
    cache: &JwksCache,
    transport: &dyn HttpTransport,
    cancellation: CancellationHandle,
) -> Result<Arc<CachedJwks>> {
    // The key ID and algorithm of the coming token are not known yet.
    load_jwks_matching(jwks_uri, cache, transport, cancellation, |_| true).await
}

async fn load_jwks(
    jwks_uri: &Url,
    cache: &JwksCache,
    transport: &dyn HttpTransport,
    cancellation: CancellationHandle,
    kid: Option<&str>,
    algorithm: Algorithm,
) -> Result<Arc<CachedJwks>> {
    load_jwks_matching(jwks_uri, cache, transport, cancellation, |jwks| {
        may_verify(jwks, kid, algorithm)
    })
    .await
}

/// Whether to verify a token with a key set already at hand, rather than to
/// request a newer one that may have the token's key.
fn may_verify(jwks: &JwkSet, kid: Option<&str>, algorithm: Algorithm) -> bool {
    kid.is_none() || find_jwk(jwks, kid, algorithm).is_some()
}

/// Returns the cached keys if they are `usable`, or requests the JWKS.
async fn load_jwks_matching(
    jwks_uri: &Url,
    cache: &JwksCache,
    transport: &dyn HttpTransport,
    cancellation: CancellationHandle,
    usable: impl Fn(&JwkSet) -> bool,
) -> Result<Arc<CachedJwks>> {
    if cancellation.is_cancelled() {
        return Err(AuthError::Cancelled);
    }
    let observed = cache.get()?;
    if let Some(keys) = &observed {
        if usable(&keys.jwks) {
            return Ok(keys.clone());
        }
    }

    // Serialize retrieval per configuration, then recheck the cache: another
    // operation may already have fetched the set while this operation waited.
    let _fetch = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(AuthError::Cancelled),
        guard = cache.0.fetch.lock() => guard,
    };
    if let Some(current) = cache.get()? {
        if observed
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(old, &current))
        {
            return Ok(current);
        }
    }
    let (jwks, max_age) = fetch_jwks(jwks_uri, transport, cancellation).await?;
    cache.store(jwks, max_age)
}

async fn fetch_jwks(
    jwks_uri: &Url,
    transport: &dyn HttpTransport,
    cancellation: CancellationHandle,
) -> Result<(JwkSet, Duration)> {
    let mut headers = HeaderMap::new();
    headers.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
    let request = HttpRequest {
        method: Method::GET,
        url: jwks_uri.clone(),
        headers,
        body: Vec::new(),
    };
    let response = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(AuthError::Cancelled),
        response = transport.execute(request, cancellation.clone()) => response?,
    };
    if !response.status.is_success() {
        return Err(AuthError::HttpStatus(response.status));
    }
    let jwks: JwkSet = serde_json::from_slice(&response.body)
        .map_err(|_| AuthError::InvalidJwks("response is not a valid JWKS"))?;
    if jwks.keys.is_empty() {
        return Err(AuthError::InvalidJwks("JWKS contains no keys"));
    }
    let max_age = jwks_cache_max_age(&response.headers);
    Ok((jwks, max_age))
}

fn jwks_cache_max_age(headers: &HeaderMap) -> Duration {
    let mut max_age = None;
    for value in headers.get_all(header::CACHE_CONTROL) {
        let Ok(value) = value.to_str() else {
            return Duration::ZERO;
        };
        for directive in value.split(',').map(str::trim) {
            let (name, value) = directive
                .split_once('=')
                .map_or((directive, None), |(name, value)| {
                    (name.trim(), Some(value.trim()))
                });
            if name.eq_ignore_ascii_case("no-cache") || name.eq_ignore_ascii_case("no-store") {
                return Duration::ZERO;
            }
            if name.eq_ignore_ascii_case("max-age") {
                // Ambiguous or invalid freshness must never extend key trust.
                if max_age.is_some() {
                    return Duration::ZERO;
                }
                let Some(value) = value else {
                    return Duration::ZERO;
                };
                let value = value
                    .strip_prefix('"')
                    .and_then(|value| value.strip_suffix('"'))
                    .unwrap_or(value);
                if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Duration::ZERO;
                }
                let Ok(seconds) = value.parse::<u64>() else {
                    return Duration::ZERO;
                };
                max_age = Some(seconds);
            }
        }
    }
    // Do not infer a lifetime from Expires without parsing Date and cache age.
    if max_age.is_none() && headers.contains_key(header::EXPIRES) {
        return Duration::ZERO;
    }
    let mut ages = headers.get_all(header::AGE).iter();
    let age = if let Some(value) = ages.next() {
        if ages.next().is_some() {
            return Duration::ZERO;
        }
        let Some(age) = value
            .to_str()
            .ok()
            .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|value| value.parse::<u64>().ok())
        else {
            return Duration::ZERO;
        };
        age
    } else {
        0
    };
    Duration::from_secs(
        max_age
            .unwrap_or(JWKS_CACHE_MAX_AGE.as_secs())
            .saturating_sub(age)
            .min(JWKS_CACHE_MAX_AGE.as_secs()),
    )
}

// The bit length of a JWK RSA modulus (`n`), ignoring leading zero bytes, or
// `None` if it is not base64url or is zero.
fn rsa_modulus_bits(modulus: &str) -> Option<usize> {
    let bytes = URL_SAFE_NO_PAD.decode(modulus).ok()?;
    let first = bytes.iter().position(|&byte| byte != 0)?;
    Some((bytes.len() - first) * 8 - bytes[first].leading_zeros() as usize)
}

fn find_jwk<'a>(jwks: &'a JwkSet, kid: Option<&str>, algorithm: Algorithm) -> Option<&'a Jwk> {
    let mut matches = jwks.keys.iter().filter(|jwk| {
        kid.is_none_or(|kid| jwk.common.key_id.as_deref() == Some(kid))
            && jwk
                .common
                .public_key_use
                .as_ref()
                .is_none_or(|key_use| matches!(key_use, PublicKeyUse::Signature))
            && jwk
                .common
                .key_operations
                .as_ref()
                .is_none_or(|operations| operations.contains(&KeyOperations::Verify))
            && jwk
                .common
                .key_algorithm
                .as_ref()
                .is_none_or(|key_algorithm| {
                    matches!(
                        (algorithm, key_algorithm),
                        (Algorithm::RS256, KeyAlgorithm::RS256)
                            | (Algorithm::ES256, KeyAlgorithm::ES256)
                    )
                })
            && matches!(
                (algorithm, &jwk.algorithm),
                (Algorithm::RS256, AlgorithmParameters::RSA(_))
                    | (
                        Algorithm::ES256,
                        AlgorithmParameters::EllipticCurve(
                            jsonwebtoken::jwk::EllipticCurveKeyParameters {
                                curve: EllipticCurve::P256,
                                ..
                            }
                        )
                    )
            )
    });
    let jwk = matches.next()?;
    matches.next().is_none().then_some(jwk)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        collections::VecDeque,
        sync::atomic::{AtomicUsize, Ordering},
    };

    use async_trait::async_trait;
    use http::StatusCode;
    use ring::{
        rand::SystemRandom,
        signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING},
    };
    use rsa::{
        pkcs1v15::SigningKey,
        sha2::Sha256,
        signature::{SignatureEncoding, Signer},
        traits::PublicKeyParts,
        PrivateKey,
    };
    use serde_json::json;

    use super::*;
    use crate::HttpResponse;

    enum TestSigningKey {
        Rsa(PrivateKey),
        Ec(EcdsaKeyPair),
    }

    pub(crate) struct TestKey {
        kid: &'static str,
        algorithm: &'static str,
        jwk: Value,
        signing_key: TestSigningKey,
    }

    impl TestKey {
        pub(crate) fn rs256() -> Self {
            Self::rs256_with_bits(2048)
        }

        fn rs256_with_bits(bits: usize) -> Self {
            let private_key = PrivateKey::new(&mut getrandom::SysRng, bits).unwrap();
            let jwk = json!({
                "kty": "RSA",
                "kid": "test-key",
                "use": "sig",
                "alg": "RS256",
                "n": URL_SAFE_NO_PAD.encode(private_key.n_bytes()),
                "e": URL_SAFE_NO_PAD.encode(private_key.e_bytes()),
            });
            Self {
                kid: "test-key",
                algorithm: "RS256",
                jwk,
                signing_key: TestSigningKey::Rsa(private_key),
            }
        }

        pub(crate) fn es256(kid: &'static str) -> Self {
            let rng = SystemRandom::new();
            let pkcs8 =
                EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
            let signing_key =
                EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng)
                    .unwrap();
            let public_key = signing_key.public_key().as_ref();
            let jwk = json!({
                "kty": "EC",
                "kid": kid,
                "use": "sig",
                "alg": "ES256",
                "crv": "P-256",
                "x": URL_SAFE_NO_PAD.encode(&public_key[1..33]),
                "y": URL_SAFE_NO_PAD.encode(&public_key[33..65]),
            });
            Self {
                kid,
                algorithm: "ES256",
                jwk,
                signing_key: TestSigningKey::Ec(signing_key),
            }
        }

        pub(crate) fn sign(&self, claims: Value) -> String {
            self.sign_payload(&serde_json::to_vec(&claims).unwrap())
        }

        /// Signs raw payload bytes, for payloads that a [`Value`] cannot
        /// represent, such as one with a duplicated claim.
        pub(crate) fn sign_payload(&self, payload: &[u8]) -> String {
            let protected = URL_SAFE_NO_PAD.encode(
                serde_json::to_vec(&json!({"alg": self.algorithm, "kid": self.kid})).unwrap(),
            );
            let payload = URL_SAFE_NO_PAD.encode(payload);
            let message = format!("{protected}.{payload}");
            let signature = match &self.signing_key {
                TestSigningKey::Rsa(private_key) => SigningKey::<Sha256>::new(private_key.clone())
                    .sign(message.as_bytes())
                    .to_vec(),
                TestSigningKey::Ec(private_key) => private_key
                    .sign(&SystemRandom::new(), message.as_bytes())
                    .unwrap()
                    .as_ref()
                    .to_vec(),
            };
            format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature))
        }
    }

    struct TestTransport {
        jwks_responses: Mutex<VecDeque<Value>>,
        requests: AtomicUsize,
    }

    impl TestTransport {
        fn new(jwks_responses: impl IntoIterator<Item = Value>) -> Self {
            Self {
                jwks_responses: Mutex::new(jwks_responses.into_iter().collect()),
                requests: AtomicUsize::new(0),
            }
        }

        fn request_count(&self) -> usize {
            self.requests.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl HttpTransport for TestTransport {
        async fn execute(
            &self,
            _request: HttpRequest,
            _cancellation: CancellationHandle,
        ) -> Result<crate::HttpResponse> {
            self.requests.fetch_add(1, Ordering::SeqCst);
            let jwks = self
                .jwks_responses
                .lock()
                .unwrap()
                .pop_front()
                .ok_or(AuthError::Transport)?;
            let mut headers = HeaderMap::new();
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("max-age=300"),
            );
            Ok(HttpResponse {
                status: StatusCode::OK,
                headers,
                body: serde_json::to_vec(&jwks).unwrap(),
            })
        }
    }

    pub(crate) struct ScriptedTransport {
        responses: Mutex<VecDeque<Result<HttpResponse>>>,
        requests: AtomicUsize,
        started: tokio::sync::Notify,
        release: tokio::sync::Semaphore,
    }

    impl ScriptedTransport {
        pub(crate) fn new(responses: Vec<Result<HttpResponse>>, blocked: bool) -> Self {
            let permits = if blocked { 0 } else { responses.len() };
            Self {
                responses: Mutex::new(responses.into()),
                requests: AtomicUsize::new(0),
                started: tokio::sync::Notify::new(),
                release: tokio::sync::Semaphore::new(permits),
            }
        }
    }

    #[async_trait]
    impl HttpTransport for ScriptedTransport {
        async fn execute(&self, _: HttpRequest, _: CancellationHandle) -> Result<HttpResponse> {
            self.requests.fetch_add(1, Ordering::SeqCst);
            self.started.notify_one();
            // Intentionally ignores cancellation: core must drop a cancelled fetch.
            self.release.acquire().await.unwrap().forget();
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected JWKS fetch")
        }
    }

    fn key_response(keys: &[&TestKey], cache_control: &str) -> HttpResponse {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_str(cache_control).unwrap(),
        );
        HttpResponse {
            status: StatusCode::OK,
            headers,
            body: serde_json::to_vec(&jwks(keys)).unwrap(),
        }
    }

    fn seed_cache(cache: &JwksCache, key: &TestKey) {
        cache
            .store(
                serde_json::from_value(jwks(&[key])).unwrap(),
                JWKS_CACHE_MAX_AGE,
            )
            .unwrap();
    }

    // Poll once to prove that the second operation is actually waiting while
    // the first retrieval is held. No sleep or scheduler timing assumptions.
    async fn assert_pending<F: std::future::Future>(mut future: std::pin::Pin<&mut F>) {
        std::future::poll_fn(|cx| {
            assert!(future.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
    }

    fn claims(issuer: &str, audience: Value, nonce: Option<&str>) -> Value {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut claims = json!({
            "iss": issuer,
            "sub": "user-123",
            "aud": audience,
            "exp": now + 300,
            "iat": now,
        });
        if let Some(nonce) = nonce {
            claims["nonce"] = json!(nonce);
        }
        claims
    }

    pub(crate) fn jwks(keys: &[&TestKey]) -> Value {
        json!({"keys": keys.iter().map(|key| key.jwk.clone()).collect::<Vec<_>>()})
    }

    const ISSUER: &str = "https://issuer.example/";

    fn jwks_uri() -> Url {
        Url::parse("https://issuer.example/keys").unwrap()
    }

    async fn validate(
        token: &str,
        jwks_cache: &JwksCache,
        transport: &dyn HttpTransport,
        expected_nonce: Option<&str>,
        require_nonce: bool,
        trusted_audiences: &BTreeSet<String>,
    ) -> Result<()> {
        validate_for_issuer(
            ISSUER,
            token,
            jwks_cache,
            transport,
            expected_nonce,
            require_nonce,
            trusted_audiences,
        )
        .await
    }

    async fn validate_for_issuer(
        issuer: &str,
        token: &str,
        jwks_cache: &JwksCache,
        transport: &dyn HttpTransport,
        expected_nonce: Option<&str>,
        require_nonce: bool,
        trusted_audiences: &BTreeSet<String>,
    ) -> Result<()> {
        let jwks_uri = jwks_uri();
        validate_id_token(
            IdTokenValidation {
                token,
                issuer,
                jwks_uri: &jwks_uri,
                client_id: "native-client",
                expected_nonce,
                require_nonce,
                trusted_audiences,
                preloaded_jwks: None,
            },
            jwks_cache,
            transport,
            CancellationHandle::new(),
        )
        .await
        .map(|_| ())
    }

    async fn validate_at(
        token: &str,
        cache: &JwksCache,
        transport: &dyn HttpTransport,
        now: u64,
        trusted_audiences: &BTreeSet<String>,
    ) -> Result<()> {
        let jwks_uri = jwks_uri();
        validate_id_token_with_clock(
            IdTokenValidation {
                token,
                issuer: ISSUER,
                jwks_uri: &jwks_uri,
                client_id: "native-client",
                expected_nonce: Some("expected-nonce"),
                require_nonce: true,
                trusted_audiences,
                preloaded_jwks: None,
            },
            cache,
            transport,
            CancellationHandle::new(),
            || Ok(now),
        )
        .await
        .map(|_| ())
    }

    fn claims_at(now: u64) -> Value {
        json!({
            "iss": "https://issuer.example/",
            "sub": "user-123",
            "aud": "native-client",
            "exp": now.saturating_add(300),
            "iat": now,
            "nonce": "expected-nonce",
        })
    }

    #[test]
    fn auth_time_within_max_age_allows_exactly_the_clock_skew_leeway() {
        let now = 1_700_000_000;
        let claims = |auth_time: Option<u64>| IdTokenClaims {
            iss: ISSUER.to_owned(),
            sub: "user-123".to_owned(),
            aud: vec!["native-client".to_owned()],
            exp: now + 300,
            iat: now,
            auth_time,
            acr: None,
            amr: None,
            azp: None,
            additional_claims: BTreeMap::new(),
        };
        let check = |auth_time: Option<u64>, max_age: u64| {
            auth_time_within_max_age(Some(&claims(auth_time)), max_age, now)
        };
        let too_old = |result: Result<()>| {
            matches!(
                result,
                Err(AuthError::InvalidIdToken("ID Token's auth_time is too old"))
            )
        };

        assert!(matches!(
            auth_time_within_max_age(None, 300, now),
            Err(AuthError::InvalidIdToken(
                "max_age was requested but the token response has no ID Token"
            ))
        ));
        assert!(matches!(
            check(None, 300),
            Err(AuthError::InvalidIdToken(
                "ID Token is missing the auth_time claim"
            ))
        ));

        // auth_time + max_age + the 60-second leeway equal to now is accepted;
        // one second older is rejected.
        check(Some(now - 360), 300).unwrap();
        assert!(too_old(check(Some(now - 361), 300)));

        // max_age = 0 leaves only the leeway.
        check(Some(now - 60), 0).unwrap();
        assert!(too_old(check(Some(now - 61), 0)));
    }

    #[tokio::test]
    async fn time_claims_allow_exactly_sixty_seconds_of_clock_skew() {
        // Deliberately unrelated to wall time: even expired-in-real-time signed
        // tokens must be evaluated solely against the injected validation clock.
        let now = 1_000_000;
        for key in [TestKey::rs256(), TestKey::es256("time-key")] {
            let cache = JwksCache::default();
            let transport = TestTransport::new([jwks(&[&key])]);
            for (claim, error) in [
                ("exp", "ID Token has expired"),
                ("iat", "issued-at time is in the future"),
                ("nbf", "ID Token is not yet valid"),
            ] {
                for offset in [0, 59, 60, 61] {
                    let mut claims = claims_at(now);
                    claims[claim] = json!(if claim == "exp" {
                        now - offset
                    } else {
                        now + offset
                    });
                    let result =
                        validate_at(&key.sign(claims), &cache, &transport, now, &BTreeSet::new())
                            .await;
                    if offset <= 60 {
                        assert!(result.is_ok(), "{claim} offset {offset}: {result:?}");
                    } else {
                        assert!(
                            matches!(result, Err(AuthError::InvalidIdToken(message)) if message == error),
                            "{claim} offset {offset}"
                        );
                    }
                }
            }
            assert_eq!(transport.request_count(), 1);
        }
    }

    #[tokio::test]
    async fn returns_the_validated_claims_and_rejects_malformed_acr_and_amr() {
        let now = 1_000_000;
        let key = TestKey::es256("claims-key");
        let cache = JwksCache::default();
        let transport = TestTransport::new([jwks(&[&key])]);
        async fn validate_claims(
            claims: Value,
            key: &TestKey,
            cache: &JwksCache,
            transport: &TestTransport,
            now: u64,
            trusted_audiences: &BTreeSet<String>,
        ) -> Result<IdTokenClaims> {
            let token = key.sign(claims);
            let jwks_uri = jwks_uri();
            validate_id_token_with_clock(
                IdTokenValidation {
                    token: &token,
                    issuer: ISSUER,
                    jwks_uri: &jwks_uri,
                    client_id: "native-client",
                    expected_nonce: Some("expected-nonce"),
                    require_nonce: true,
                    trusted_audiences,
                    preloaded_jwks: None,
                },
                cache,
                transport,
                CancellationHandle::new(),
                || Ok(now),
            )
            .await
        }

        // The token carries an additional audience; trust it so the acr and
        // amr checks below, not the audience trust policy, are what is under
        // test.
        let trusted = BTreeSet::from(["second".to_owned()]);

        let mut claims = claims_at(now);
        claims["aud"] = json!(["second", "native-client"]);
        claims["azp"] = json!("native-client");
        claims["auth_time"] = json!(now - 10);
        claims["acr"] = json!("urn:example:loa:2");
        claims["amr"] = json!(["pwd", "otp"]);
        claims["email"] = json!("user@example.com");
        claims["nbf"] = json!(now - 1);
        let validated = validate_claims(claims, &key, &cache, &transport, now, &trusted)
            .await
            .unwrap();
        assert_eq!(
            validated,
            IdTokenClaims {
                iss: ISSUER.to_owned(),
                sub: "user-123".to_owned(),
                aud: vec!["native-client".to_owned(), "second".to_owned()],
                exp: now + 300,
                iat: now,
                auth_time: Some(now - 10),
                acr: Some("urn:example:loa:2".to_owned()),
                amr: Some(vec!["pwd".to_owned(), "otp".to_owned()]),
                azp: Some("native-client".to_owned()),
                additional_claims: BTreeMap::from([
                    ("email".to_owned(), json!("user@example.com")),
                    ("nbf".to_owned(), json!(now - 1)),
                    ("nonce".to_owned(), json!("expected-nonce")),
                ]),
            }
        );

        for (claim, value) in [
            ("acr", json!(1)),
            ("acr", json!(null)),
            ("acr", json!(["urn:example:loa:2"])),
            ("amr", json!(null)),
            ("amr", json!("pwd")),
            ("amr", json!([1])),
            ("amr", json!({})),
        ] {
            let mut claims = claims_at(now);
            claims[claim] = value;
            assert!(
                matches!(
                    validate_claims(claims, &key, &cache, &transport, now, &BTreeSet::new()).await,
                    Err(AuthError::InvalidIdToken(_))
                ),
                "accepted malformed {claim}"
            );
        }
    }

    #[test]
    fn stored_id_tokens_with_unreadable_authentication_claims_keep_the_other_claims() {
        // Versions up to 0.9.0 accepted ID Tokens without checking these claims.
        let key = TestKey::rs256();
        let mut claims = claims_at(1_000);
        claims["acr"] = json!(1);
        claims["amr"] = json!("pwd");
        claims["auth_time"] = json!("not-a-number");
        let stored = IdTokenClaims::read_stored(&key.sign(claims)).unwrap();
        assert_eq!(stored.sub, "user-123");
        assert_eq!(
            (stored.auth_time, stored.acr, stored.amr),
            (None, None, None)
        );
        assert_eq!(
            stored.additional_claims,
            BTreeMap::from([("nonce".to_owned(), json!("expected-nonce"))])
        );

        let payload = serde_json::to_string(&claims_at(1_000)).unwrap();
        let duplicated = format!(
            "{},\"acr\":\"a\",\"acr\":\"b\",\"amr\":[\"pwd\"]}}",
            payload.strip_suffix('}').unwrap()
        );
        let stored = IdTokenClaims::read_stored(&key.sign_payload(duplicated.as_bytes())).unwrap();
        assert_eq!(stored.acr, None);
        assert_eq!(stored.amr, Some(vec!["pwd".to_owned()]));

        let mut claims = claims_at(1_000);
        claims["acr"] = json!(null);
        claims["amr"] = json!(null);
        let stored = IdTokenClaims::read_stored(&key.sign(claims)).unwrap();
        assert_eq!(stored.sub, "user-123");
        assert_eq!((stored.acr, stored.amr), (None, None));

        assert_eq!(IdTokenClaims::read_stored("not.a.jwt"), None);
    }

    #[tokio::test]
    async fn time_claims_reject_missing_required_and_malformed_values() {
        let now = 1_000_000;
        let key = TestKey::es256("time-key");
        let cache = JwksCache::default();
        let transport = TestTransport::new([jwks(&[&key])]);
        for claim in ["exp", "iat", "nbf"] {
            for value in [
                json!("1000000"),
                json!(-1),
                json!(1000000.5),
                json!(true),
                json!({}),
                json!([]),
            ] {
                let mut claims = claims_at(now);
                claims[claim] = value;
                assert!(
                    matches!(
                        validate_at(&key.sign(claims), &cache, &transport, now, &BTreeSet::new())
                            .await,
                        Err(AuthError::InvalidIdToken(_))
                    ),
                    "accepted malformed {claim}"
                );
            }
        }
        for claim in ["exp", "iat"] {
            for null in [false, true] {
                let mut claims = claims_at(now);
                if null {
                    claims[claim] = Value::Null;
                } else {
                    claims.as_object_mut().unwrap().remove(claim);
                }
                assert!(
                    matches!(
                        validate_at(&key.sign(claims), &cache, &transport, now, &BTreeSet::new())
                            .await,
                        Err(AuthError::InvalidIdToken(_))
                    ),
                    "accepted missing/null {claim}"
                );
            }
        }
        // nbf is optional; serde treats an explicit null like an absent value.
        for null in [false, true] {
            let mut claims = claims_at(now);
            if null {
                claims["nbf"] = Value::Null;
            }
            validate_at(&key.sign(claims), &cache, &transport, now, &BTreeSet::new())
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn issuer_is_compared_as_an_exact_string() {
        let key = TestKey::es256("issuer-key");
        for (issuer, iss, accepted) in [
            ("https://issuer.example", "https://issuer.example", true),
            ("https://issuer.example", "https://issuer.example/", false),
            ("https://issuer.example/", "https://issuer.example/", true),
            ("https://issuer.example/", "https://issuer.example", false),
            (
                "https://issuer.example/tenant",
                "https://issuer.example/tenant",
                true,
            ),
            (
                "https://issuer.example/tenant",
                "https://issuer.example/tenant/",
                false,
            ),
            (
                "https://issuer.example/tenant/",
                "https://issuer.example/tenant/",
                true,
            ),
            (
                "https://issuer.example/tenant/",
                "https://issuer.example/tenant",
                false,
            ),
        ] {
            let token = key.sign(claims(iss, json!("native-client"), None));
            let transport = TestTransport::new([jwks(&[&key])]);
            let result = validate_for_issuer(
                issuer,
                &token,
                &JwksCache::default(),
                &transport,
                None,
                false,
                &BTreeSet::new(),
            )
            .await;
            if accepted {
                assert!(result.is_ok(), "{issuer} vs {iss}: {result:?}");
            } else {
                assert!(
                    matches!(result, Err(AuthError::InvalidIdToken(_))),
                    "{issuer} vs {iss} must be rejected"
                );
            }
        }
    }

    #[tokio::test]
    async fn time_claim_arithmetic_does_not_overflow() {
        let key = TestKey::es256("time-key");
        let cache = JwksCache::default();
        let transport = TestTransport::new([jwks(&[&key])]);
        for now in [0, u64::MAX] {
            let mut claims = claims_at(now);
            claims["nbf"] = json!(now);
            validate_at(&key.sign(claims), &cache, &transport, now, &BTreeSet::new())
                .await
                .unwrap();
        }
        let mut claims = claims_at(0);
        claims["exp"] = json!(0);
        assert!(matches!(
            validate_at(
                &key.sign(claims),
                &cache,
                &transport,
                u64::MAX,
                &BTreeSet::new()
            )
            .await,
            Err(AuthError::InvalidIdToken("ID Token has expired"))
        ));
    }

    #[tokio::test]
    async fn validates_rs256_and_es256_signatures_and_claims() {
        for key in [TestKey::rs256(), TestKey::es256("test-key")] {
            let token = key.sign(claims(
                "https://issuer.example/",
                json!("native-client"),
                Some("expected-nonce"),
            ));
            let transport = TestTransport::new([jwks(&[&key])]);

            validate(
                &token,
                &JwksCache::default(),
                &transport,
                Some("expected-nonce"),
                true,
                &BTreeSet::new(),
            )
            .await
            .unwrap();
            assert_eq!(transport.request_count(), 1);
        }
    }

    #[tokio::test]
    async fn rejects_none_and_hmac_signing_algorithms_before_fetching_keys() {
        let valid_claims = claims("https://issuer.example/", json!("native-client"), None);
        let none_header =
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(&json!({"alg": "none"})).unwrap());
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&valid_claims).unwrap());
        let none_token = format!("{none_header}.{payload}.");
        let hmac_token = jsonwebtoken::encode(
            &jsonwebtoken::Header::new(Algorithm::HS256),
            &valid_claims,
            &jsonwebtoken::EncodingKey::from_secret(b"test-secret").unwrap(),
        )
        .unwrap();

        for token in [none_token, hmac_token] {
            let transport = TestTransport::new([]);
            assert!(matches!(
                validate(
                    &token,
                    &JwksCache::default(),
                    &transport,
                    None,
                    false,
                    &BTreeSet::new()
                )
                .await,
                Err(AuthError::InvalidIdToken(_))
            ));
            assert_eq!(transport.request_count(), 0);
        }
    }

    #[tokio::test]
    async fn rejects_correctly_signed_tokens_from_rsa_keys_below_2048_bits() {
        let key = TestKey::rs256_with_bits(1024);
        let token = key.sign(claims(
            "https://issuer.example/",
            json!("native-client"),
            None,
        ));
        let transport = TestTransport::new([jwks(&[&key])]);

        assert!(matches!(
            validate(
                &token,
                &JwksCache::default(),
                &transport,
                None,
                false,
                &BTreeSet::new()
            )
            .await,
            Err(AuthError::InvalidJwks(
                "RSA signing key is shorter than 2048 bits"
            ))
        ));
    }

    #[test]
    fn rsa_modulus_bits_ignores_leading_zero_bytes() {
        let bits = |bytes: &[u8]| rsa_modulus_bits(&URL_SAFE_NO_PAD.encode(bytes));
        assert_eq!(bits(&[0x00, 0x01, 0xff]), Some(9));
        assert_eq!(bits(&[0x80; 256]), Some(2048));
        assert_eq!(bits(&[0x7f; 256]), Some(2047));
        assert_eq!(bits(&[0x00; 4]), None);
        assert_eq!(rsa_modulus_bits("not base64url!"), None);
    }

    #[tokio::test]
    async fn rejects_invalid_claims_and_signatures() {
        let key = TestKey::rs256();
        let jwks_cache = JwksCache::default();
        let transport = TestTransport::new([jwks(&[&key])]);
        let valid_claims = claims(
            "https://issuer.example/",
            json!("native-client"),
            Some("expected-nonce"),
        );

        let wrong_nonce = key.sign(valid_claims.clone());
        assert!(matches!(
            validate(
                &wrong_nonce,
                &jwks_cache,
                &transport,
                Some("different-nonce"),
                true,
                &BTreeSet::new()
            )
            .await,
            Err(AuthError::InvalidIdToken(
                "nonce does not match the request"
            ))
        ));

        let missing_nonce = key.sign(claims(
            "https://issuer.example/",
            json!("native-client"),
            None,
        ));
        assert!(matches!(
            validate(
                &missing_nonce,
                &jwks_cache,
                &transport,
                Some("expected-nonce"),
                true,
                &BTreeSet::new()
            )
            .await,
            Err(AuthError::InvalidIdToken(
                "nonce does not match the request"
            ))
        ));

        let wrong_audience = key.sign(claims(
            "https://issuer.example/",
            json!("another-client"),
            Some("expected-nonce"),
        ));
        assert!(matches!(
            validate(
                &wrong_audience,
                &jwks_cache,
                &transport,
                Some("expected-nonce"),
                true,
                &BTreeSet::new()
            )
            .await,
            Err(AuthError::InvalidIdToken(
                "signature or required claims are invalid"
            ))
        ));

        let wrong_issuer = key.sign(claims(
            "https://other.example/",
            json!("native-client"),
            Some("expected-nonce"),
        ));
        assert!(matches!(
            validate(
                &wrong_issuer,
                &jwks_cache,
                &transport,
                Some("expected-nonce"),
                true,
                &BTreeSet::new()
            )
            .await,
            Err(AuthError::InvalidIdToken(
                "signature or required claims are invalid"
            ))
        ));

        let mut expired_claims = claims(
            "https://issuer.example/",
            json!("native-client"),
            Some("expected-nonce"),
        );
        expired_claims["exp"] = json!(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            .saturating_sub(120));
        let expired = key.sign(expired_claims);
        assert!(matches!(
            validate(
                &expired,
                &jwks_cache,
                &transport,
                Some("expected-nonce"),
                true,
                &BTreeSet::new()
            )
            .await,
            Err(AuthError::InvalidIdToken("ID Token has expired"))
        ));

        let mut future_issued_claims = claims(
            "https://issuer.example/",
            json!("native-client"),
            Some("expected-nonce"),
        );
        future_issued_claims["iat"] = json!(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            .saturating_add(CLOCK_SKEW_LEEWAY_SECONDS + 120));
        let future_issued = key.sign(future_issued_claims);
        assert!(matches!(
            validate(
                &future_issued,
                &jwks_cache,
                &transport,
                Some("expected-nonce"),
                true,
                &BTreeSet::new()
            )
            .await,
            Err(AuthError::InvalidIdToken("issued-at time is in the future"))
        ));

        let valid = key.sign(valid_claims);
        let mut altered_signature = valid.clone();
        let last = altered_signature.pop().unwrap();
        altered_signature.push(if last == 'a' { 'b' } else { 'a' });
        assert!(matches!(
            validate(
                &altered_signature,
                &jwks_cache,
                &transport,
                Some("expected-nonce"),
                true,
                &BTreeSet::new()
            )
            .await,
            Err(AuthError::InvalidIdToken(
                "signature or required claims are invalid"
            ))
        ));
    }

    #[tokio::test]
    async fn refreshes_cached_jwks_for_an_unknown_key_id() {
        let old_key = TestKey::es256("old-key");
        let new_key = TestKey::es256("new-key");
        let cache = JwksCache::default();
        let transport = TestTransport::new([jwks(&[&old_key]), jwks(&[&new_key])]);

        let old_token = old_key.sign(claims(
            "https://issuer.example/",
            json!("native-client"),
            None,
        ));
        validate(
            &old_token,
            &cache,
            &transport,
            None,
            false,
            &BTreeSet::new(),
        )
        .await
        .unwrap();
        assert_eq!(transport.request_count(), 1);

        let new_token = new_key.sign(claims(
            "https://issuer.example/",
            json!("native-client"),
            None,
        ));
        validate(
            &new_token,
            &cache,
            &transport,
            None,
            false,
            &BTreeSet::new(),
        )
        .await
        .unwrap();
        assert_eq!(transport.request_count(), 2);

        validate(
            &new_token,
            &cache,
            &transport,
            None,
            false,
            &BTreeSet::new(),
        )
        .await
        .unwrap();
        assert_eq!(transport.request_count(), 2);
    }

    #[tokio::test]
    async fn applies_audience_trust_and_authorized_party_policy() {
        let key = TestKey::es256("test-key");
        let transport = TestTransport::new([jwks(&[&key])]);
        let cache = JwksCache::default();
        let additional = "https://additional.example";
        let trusted = BTreeSet::from([additional.to_owned()]);
        let default = BTreeSet::new();

        let sign = |aud: Value, azp: Option<&str>| {
            let mut c = claims("https://issuer.example/", aud, None);
            if let Some(azp) = azp {
                c["azp"] = json!(azp);
            }
            key.sign(c)
        };

        // A token whose only audience is the client ID is accepted under the
        // default (empty) trust list, as before.
        let single = sign(json!("native-client"), None);
        validate(&single, &cache, &transport, None, false, &default)
            .await
            .unwrap();

        // Additional audiences listed in the trust list are accepted whether
        // or not the token carries azp: the trust list, not the authorized
        // party, governs them (Core 3.1.3.7 items 3-5).
        let multiple = json!(["native-client", additional]);
        validate(
            &sign(multiple.clone(), None),
            &cache,
            &transport,
            None,
            false,
            &trusted,
        )
        .await
        .unwrap();
        validate(
            &sign(multiple.clone(), Some("native-client")),
            &cache,
            &transport,
            None,
            false,
            &trusted,
        )
        .await
        .unwrap();

        // The same token is rejected under the default trust list whether or
        // not azp names the client (the issue's reproduction), and the trust
        // check reports before the azp check.
        for token in [
            sign(multiple.clone(), None),
            sign(multiple.clone(), Some("native-client")),
            sign(multiple.clone(), Some("another-client")),
        ] {
            assert!(matches!(
                validate(&token, &cache, &transport, None, false, &default).await,
                Err(AuthError::InvalidIdToken(
                    "ID Token contains an untrusted audience"
                ))
            ));
        }

        // A present azp that is not the client ID is still rejected, even when
        // every audience is trusted.
        assert!(matches!(
            validate(
                &sign(multiple, Some("another-client")),
                &cache,
                &transport,
                None,
                false,
                &trusted
            )
            .await,
            Err(AuthError::InvalidIdToken(
                "authorized party does not match the client"
            ))
        ));
    }

    #[tokio::test]
    async fn failed_refresh_preserves_valid_cache_and_allows_later_retry() {
        let old = TestKey::es256("old");
        let new = TestKey::es256("new");
        let old_token = old.sign(claims_at(1_000_000));
        let new_token = new.sign(claims_at(1_000_000));
        let mut malformed = key_response(&[&new], "max-age=300");
        malformed.body = b"not json".to_vec();
        let mut unavailable = key_response(&[&new], "max-age=300");
        unavailable.status = StatusCode::SERVICE_UNAVAILABLE;
        for failure in [
            Err(AuthError::Transport),
            Ok(unavailable),
            Ok(malformed),
            Ok(key_response(&[], "max-age=300")),
        ] {
            let cache = JwksCache::default();
            seed_cache(&cache, &old);
            let transport = ScriptedTransport::new(
                vec![failure, Ok(key_response(&[&new], "max-age=300"))],
                false,
            );
            assert!(matches!(
                validate_at(&new_token, &cache, &transport, 1_000_000, &BTreeSet::new()).await,
                Err(AuthError::Transport | AuthError::HttpStatus(_) | AuthError::InvalidJwks(_))
            ));
            // The failed refresh neither validates the unknown key nor discards
            // an unexpired trusted key. No stale fallback for the new token.
            validate_at(&old_token, &cache, &transport, 1_000_000, &BTreeSet::new())
                .await
                .unwrap();
            assert_eq!(transport.requests.load(Ordering::SeqCst), 1);
            validate_at(&new_token, &cache, &transport, 1_000_000, &BTreeSet::new())
                .await
                .unwrap();
            assert_eq!(transport.requests.load(Ordering::SeqCst), 2);
        }
    }

    #[tokio::test]
    async fn expired_cache_is_not_used_when_retrieval_fails() {
        let key = TestKey::es256("old");
        let cache = JwksCache::default();
        seed_cache(&cache, &key);
        {
            let mut value = cache.0.value.lock().unwrap();
            Arc::get_mut(value.as_mut().unwrap()).unwrap().expires_at =
                Instant::now() - Duration::from_secs(1);
        }
        let transport = ScriptedTransport::new(
            vec![
                Err(AuthError::Transport),
                Ok(key_response(&[&key], "max-age=300")),
            ],
            false,
        );
        let token = key.sign(claims_at(1_000_000));
        assert!(matches!(
            validate_at(&token, &cache, &transport, 1_000_000, &BTreeSet::new()).await,
            Err(AuthError::Transport)
        ));
        validate_at(&token, &cache, &transport, 1_000_000, &BTreeSet::new())
            .await
            .unwrap();
        assert_eq!(transport.requests.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn concurrent_cold_loads_and_rotations_fetch_only_once() {
        let old = TestKey::es256("old");
        let new = TestKey::es256("new");
        let token = new.sign(claims_at(1_000_000));
        let default = BTreeSet::new();
        // Also cover a refreshed set that still lacks the requested kid: queued
        // validators must not each issue another refresh for the same snapshot.
        for seeded in [false, true] {
            for found in [false, true] {
                let cache = JwksCache::default();
                if seeded {
                    seed_cache(&cache, &old);
                }
                let cloned_cache = cache.clone();
                let transport = ScriptedTransport::new(
                    vec![Ok(key_response(
                        &[if found { &new } else { &old }],
                        "max-age=300",
                    ))],
                    true,
                );
                let first = validate_at(&token, &cache, &transport, 1_000_000, &default);
                tokio::pin!(first);
                tokio::select! {
                    _ = transport.started.notified() => {},
                    result = &mut first => panic!("fetch should block: {result:?}"),
                }
                let second = validate_at(&token, &cloned_cache, &transport, 1_000_000, &default);
                tokio::pin!(second);
                assert_pending(second.as_mut()).await;
                assert_eq!(transport.requests.load(Ordering::SeqCst), 1);
                transport.release.add_permits(1);
                let (first, second) = tokio::join!(first, second);
                for result in [first, second] {
                    if found {
                        result.unwrap();
                    } else {
                        assert!(matches!(
                            result,
                            Err(AuthError::InvalidIdToken(
                                "no matching trusted signing key was found"
                            ))
                        ));
                    }
                }
                assert_eq!(transport.requests.load(Ordering::SeqCst), 1);
                // New set remains cached, so an older in-flight load cannot
                // overwrite it after publication.
                assert!(find_jwk(
                    &cache.get().unwrap().unwrap().jwks,
                    Some(if found { "new" } else { "old" }),
                    Algorithm::ES256
                )
                .is_some());
            }
        }
    }

    #[tokio::test]
    async fn cancelling_a_waiter_does_not_cancel_the_active_fetch() {
        let key = TestKey::es256("key");
        let cache = JwksCache::default();
        let transport =
            ScriptedTransport::new(vec![Ok(key_response(&[&key], "max-age=300"))], true);
        let uri = jwks_uri();
        let first = load_jwks(
            &uri,
            &cache,
            &transport,
            CancellationHandle::new(),
            Some("key"),
            Algorithm::ES256,
        );
        tokio::pin!(first);
        tokio::select! {
            _ = transport.started.notified() => {},
            result = &mut first => panic!("fetch should block: {:?}", result.err()),
        }
        let cancellation = CancellationHandle::new();
        let second = load_jwks(
            &uri,
            &cache,
            &transport,
            cancellation.clone(),
            Some("key"),
            Algorithm::ES256,
        );
        tokio::pin!(second);
        assert_pending(second.as_mut()).await;
        cancellation.cancel();
        assert!(matches!(second.await, Err(AuthError::Cancelled)));
        assert_eq!(transport.requests.load(Ordering::SeqCst), 1);
        transport.release.add_permits(1);
        first.await.unwrap();
    }

    #[tokio::test]
    async fn cancelled_fetch_releases_the_lock_for_another_operation() {
        let key = TestKey::es256("key");
        let cache = JwksCache::default();
        let transport =
            ScriptedTransport::new(vec![Ok(key_response(&[&key], "max-age=300"))], true);
        let uri = jwks_uri();
        let cancellation = CancellationHandle::new();
        let first = load_jwks(
            &uri,
            &cache,
            &transport,
            cancellation.clone(),
            Some("key"),
            Algorithm::ES256,
        );
        tokio::pin!(first);
        tokio::select! {
            _ = transport.started.notified() => {},
            result = &mut first => panic!("fetch should block: {:?}", result.err()),
        }
        cancellation.cancel();
        assert!(matches!(first.await, Err(AuthError::Cancelled)));
        assert!(cache.get().unwrap().is_none());
        transport.release.add_permits(1);
        load_jwks(
            &uri,
            &cache,
            &transport,
            CancellationHandle::new(),
            Some("key"),
            Algorithm::ES256,
        )
        .await
        .unwrap();
        assert_eq!(transport.requests.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn already_cancelled_operation_does_not_use_cached_keys_or_fetch() {
        let key = TestKey::es256("key");
        let cache = JwksCache::default();
        seed_cache(&cache, &key);
        let transport = ScriptedTransport::new(vec![], false);
        let uri = jwks_uri();
        let cancellation = CancellationHandle::new();
        cancellation.cancel();
        assert!(matches!(
            load_jwks(
                &uri,
                &cache,
                &transport,
                cancellation,
                Some("key"),
                Algorithm::ES256
            )
            .await,
            Err(AuthError::Cancelled)
        ));
        assert_eq!(transport.requests.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn noncacheable_keys_are_refetched_for_each_validation() {
        let key = TestKey::es256("key");
        let token = key.sign(claims_at(1_000_000));
        for directive in ["no-store", "no-cache", "max-age=0", "max-age=invalid"] {
            let cache = JwksCache::default();
            let transport = ScriptedTransport::new(
                vec![
                    Ok(key_response(&[&key], directive)),
                    Ok(key_response(&[&key], directive)),
                ],
                false,
            );
            for _ in 0..2 {
                validate_at(&token, &cache, &transport, 1_000_000, &BTreeSet::new())
                    .await
                    .unwrap();
                assert!(cache.get().unwrap().is_none());
            }
            assert_eq!(transport.requests.load(Ordering::SeqCst), 2);
        }
    }

    #[tokio::test]
    async fn preloaded_keys_are_used_after_the_cached_set_expires() {
        let key = TestKey::es256("key");
        let token = key.sign(claims_at(1_000_000));
        let cache = JwksCache::default();
        let transport =
            ScriptedTransport::new(vec![Ok(key_response(&[&key], "max-age=300"))], false);
        let uri = jwks_uri();
        let preloaded = preload_jwks(&uri, &cache, &transport, CancellationHandle::new())
            .await
            .unwrap();
        // The set expires between the preload and the validation.
        *cache.0.value.lock().unwrap() = Some(Arc::new(CachedJwks {
            expires_at: Instant::now(),
            jwks: preloaded.jwks.clone(),
        }));
        assert!(cache.get().unwrap().is_none());

        let trusted_audiences = BTreeSet::new();
        let cancellation = CancellationHandle::new();
        let validate = || {
            validate_id_token_with_clock(
                IdTokenValidation {
                    token: &token,
                    issuer: ISSUER,
                    jwks_uri: &uri,
                    client_id: "native-client",
                    expected_nonce: Some("expected-nonce"),
                    require_nonce: true,
                    trusted_audiences: &trusted_audiences,
                    preloaded_jwks: Some(&preloaded),
                },
                &cache,
                &transport,
                cancellation.clone(),
                || Ok(1_000_000),
            )
        };
        validate().await.unwrap();
        assert_eq!(transport.requests.load(Ordering::SeqCst), 1);

        // Cancellation applies although no request is needed.
        cancellation.cancel();
        assert!(matches!(validate().await, Err(AuthError::Cancelled)));
    }

    #[test]
    fn jwks_cache_directives_cannot_extend_trust_ambiguously() {
        for (directives, expected) in [
            (vec![], 300),
            (vec!["public"], 300),
            (vec!["MAX-AGE = \"30\""], 30),
            (vec!["max-age=18446744073709551615"], 300),
            (vec!["max-age=0"], 0),
            (vec!["max-age"], 0),
            (vec!["max-age=-1"], 0),
            (vec!["max-age=+1"], 0),
            (vec!["max-age=1.5"], 0),
            (vec!["max-age="], 0),
            (vec!["max-age=18446744073709551616"], 0),
            (vec!["max-age=\"30"], 0),
            (vec!["max-age=30,max-age=300"], 0),
            (vec!["max-age=30", "max-age=300"], 0),
            (vec!["max-age=300", "NO-STORE"], 0),
            (vec!["max-age=300", "no-cache=\"keys\""], 0),
        ] {
            let mut headers = HeaderMap::new();
            for directive in &directives {
                headers.append(
                    header::CACHE_CONTROL,
                    HeaderValue::from_str(directive).unwrap(),
                );
            }
            assert_eq!(
                jwks_cache_max_age(&headers),
                Duration::from_secs(expected),
                "{directives:?}"
            );
        }
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_bytes(&[0xff]).unwrap(),
        );
        assert_eq!(jwks_cache_max_age(&headers), Duration::ZERO);
    }

    #[test]
    fn jwks_cache_accounts_for_age_and_unsupported_expires() {
        for (age, expected) in [
            ("10", 20),
            ("30", 0),
            ("1000", 0),
            ("18446744073709551615", 0),
            ("invalid", 0),
            ("-1", 0),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("max-age=30"),
            );
            headers.insert(header::AGE, HeaderValue::from_str(age).unwrap());
            assert_eq!(jwks_cache_max_age(&headers), Duration::from_secs(expected));
        }
        let mut headers = HeaderMap::new();
        headers.append(header::AGE, HeaderValue::from_static("1"));
        headers.append(header::AGE, HeaderValue::from_static("2"));
        assert_eq!(jwks_cache_max_age(&headers), Duration::ZERO);
        headers.clear();
        headers.insert(
            header::EXPIRES,
            HeaderValue::from_static("Wed, 01 Jan 2031 00:00:00 GMT"),
        );
        assert_eq!(jwks_cache_max_age(&headers), Duration::ZERO);
    }

    #[test]
    fn honors_jwks_cache_control_and_caps_cache_lifetime() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("max-age=30"),
        );
        assert_eq!(jwks_cache_max_age(&headers), Duration::from_secs(30));

        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("max-age=3600"),
        );
        assert_eq!(jwks_cache_max_age(&headers), JWKS_CACHE_MAX_AGE);

        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        assert_eq!(jwks_cache_max_age(&headers), Duration::ZERO);
    }
}
