//! The `OAuth` flows of the client: token grants, PKCE, device authorization and discovery. Each reads an answer of
//! at most [`BODY_LIMIT`] bytes.

#[cfg(feature = "pkce")]
use crate::base64::base64url;

// `Pkce::new`: wasm32 has no OS randomness without configuration. A browser passes its own verifier.
#[cfg(all(feature = "pkce", not(target_arch = "wasm32")))]
mod random;
mod refreshing;
use crate::auth::HIDDEN;
use crate::{
    ClientError, Request, Response, Transport, base64::base64, codec::json_decode, message::Message,
    params::percent_encode, reject::BODY_LIMIT,
};
pub use refreshing::Refreshing;
use std::fmt;

/// An `OAuth2` access token from a token endpoint. Its `Debug` hides both tokens.
#[derive(Clone, PartialEq, Eq, serde::Deserialize)]
#[non_exhaustive]
pub struct Token {
    /// The bearer credential.
    pub access_token: String,
    /// Usually `Bearer`.
    #[serde(default)]
    pub token_type: String,
    /// Lifetime in seconds if the server says.
    #[serde(default)]
    pub expires_in: Option<u64>,
    /// For [`exchange_refresh_token`] if the server issued one.
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// Granted scopes if they differ from the requested ones.
    #[serde(default)]
    pub scope: Option<String>,
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Token")
            .field("access_token", &HIDDEN)
            .field("token_type", &self.token_type)
            .field("expires_in", &self.expires_in)
            .field("refresh_token", &self.refresh_token.as_ref().map(|_| HIDDEN))
            .field("scope", &self.scope)
            .finish()
    }
}

/// The registration of this program at the authorization server: its client ID and, for a confidential client, its
/// secret. Every flow function accepts it. Its `Debug` hides the secret.
#[derive(Clone, PartialEq, Eq)]
pub struct OAuthClient {
    id: String,
    secret: Option<String>,
}

impl OAuthClient {
    /// Returns a public client: it sends its ID and no secret.
    pub fn new(id: impl Into<String>) -> Self {
        Self { id: id.into(), secret: None }
    }

    /// Returns this client with `secret`: it then authenticates with HTTP basic auth.
    #[must_use]
    pub fn with_secret(mut self, secret: impl Into<String>) -> Self {
        self.secret = Some(secret.into());
        self
    }

    /// The client ID.
    pub fn id(&self) -> &str {
        &self.id
    }
}

impl fmt::Debug for OAuthClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthClient")
            .field("id", &self.id)
            .field("secret", &self.secret.as_ref().map(|_| HIDDEN))
            .finish()
    }
}

/// Sends a token request with form `fields`. A client with a secret authenticates by HTTP basic auth. Otherwise its
/// ID goes in the form.
async fn token_call<T: Transport>(
    transport: &T,
    token_url: &str,
    mut fields: Vec<String>,
    app: &OAuthClient,
) -> Result<Token, ClientError> {
    if app.secret.is_none() {
        fields.push(format!("client_id={}", percent_encode(&app.id, false)));
    }
    let mut req = token_request(token_url, &fields)?;
    if let Some(secret) = &app.secret {
        req.set_header(
            "Authorization",
            format!(
                "Basic {}",
                base64(format!("{}:{}", percent_encode(&app.id, false), percent_encode(secret, false)).as_bytes())
            ),
        )?;
    }
    let resp = crate::send(transport, req, BODY_LIMIT).await?;
    answer(resp)
}

fn scope_field(scopes: impl IntoIterator<Item = &'static str>) -> Option<String> {
    let scopes: Vec<&str> = scopes.into_iter().collect();
    (!scopes.is_empty()).then(|| format!("scope={}", percent_encode(&scopes.join(" "), false)))
}

/// Returns a token from the `OAuth2` password grant (RFC 6749 section 4.3). OAuth 2.1 deprecates it.
/// Errors: a transport failure or a non-2xx or undecodable token response.
pub async fn exchange_password<T: Transport>(
    transport: &T,
    token_url: &str,
    username: &str,
    password: &str,
    app: &OAuthClient,
    scopes: impl IntoIterator<Item = &'static str>,
) -> Result<Token, ClientError> {
    let mut fields = vec![
        "grant_type=password".to_owned(),
        format!("username={}", percent_encode(username, false)),
        format!("password={}", percent_encode(password, false)),
    ];
    fields.extend(scope_field(scopes));
    token_call(transport, token_url, fields, app).await
}

/// Returns a fresh access token from a refresh token (RFC 6749 section 6).
///
/// The token keeps `refresh` when the server issues no new one.
/// Errors: a transport failure or a non-2xx or undecodable token response.
pub async fn exchange_refresh_token<T: Transport>(
    transport: &T,
    token_url: &str,
    refresh: &str,
    app: &OAuthClient,
) -> Result<Token, ClientError> {
    let fields =
        vec!["grant_type=refresh_token".to_owned(), format!("refresh_token={}", percent_encode(refresh, false))];
    let mut token = token_call(transport, token_url, fields, app).await?;
    token.refresh_token.get_or_insert_with(|| refresh.to_owned());
    Ok(token)
}

/// Returns a [`Refreshing`] source that starts with `token` and renews it with its refresh token at `token_url`.
///
/// A renewal without a refresh token fails with [`ClientError::MissingCredentials`]: the user signs in again.
pub fn refreshing<T: Transport>(transport: T, token_url: &'static str, app: OAuthClient, token: Token) -> Refreshing {
    Refreshing::new(token, move |expiring: Token| {
        let (transport, app) = (transport.clone(), app.clone());
        async move {
            let refresh = expiring
                .refresh_token
                .ok_or_else(|| ClientError::MissingCredentials("a refresh token: sign in again".to_owned()))?;
            exchange_refresh_token(&transport, token_url, &refresh, &app).await
        }
    })
}

/// The OS gave no randomness for a PKCE verifier. Its `source` is the error of the OS.
#[cfg(feature = "pkce")]
#[derive(Debug)]
pub struct NoRandomness(Box<dyn std::error::Error + Send + Sync>);

#[cfg(feature = "pkce")]
impl fmt::Display for NoRandomness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the OS gave no randomness for a PKCE verifier")
    }
}

#[cfg(feature = "pkce")]
impl std::error::Error for NoRandomness {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&*self.0)
    }
}

/// A PKCE pair (RFC 7636). Send `challenge` in the authorization URL. Keep
/// `verifier` for the code exchange. Its `Debug` hides the verifier.
#[cfg(feature = "pkce")]
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Pkce {
    /// The secret kept by the client.
    pub verifier: String,
    /// `BASE64URL(SHA256(verifier))`. It is sent with `code_challenge_method=S256`.
    pub challenge: String,
}

#[cfg(feature = "pkce")]
impl fmt::Debug for Pkce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pkce").field("verifier", &HIDDEN).field("challenge", &self.challenge).finish()
    }
}

#[cfg(feature = "pkce")]
impl Pkce {
    /// Creates the pair for a verifier from a CSPRNG (43 to 128 unreserved
    /// characters). Outside wasm32 `Pkce::new` makes one.
    pub fn from_verifier(verifier: &str) -> Self {
        Self { verifier: verifier.to_owned(), challenge: base64url(&hmac_sha256::Hash::hash(verifier.as_bytes())) }
    }
}

/// Returns the URL to send the user to for an authorization code (RFC 6749 section 4.1.1 with PKCE).
#[cfg(feature = "pkce")]
pub fn authorization_url(
    base: &str,
    app: &OAuthClient,
    redirect_uri: &str,
    scopes: impl IntoIterator<Item = &'static str>,
    state: &str,
    pkce: &Pkce,
) -> String {
    let mut q = vec![
        "response_type=code".to_owned(),
        format!("client_id={}", percent_encode(&app.id, false)),
        format!("redirect_uri={}", percent_encode(redirect_uri, false)),
        format!("state={}", percent_encode(state, false)),
        format!("code_challenge={}", percent_encode(&pkce.challenge, false)),
        "code_challenge_method=S256".to_owned(),
    ];
    q.extend(scope_field(scopes));
    format!("{base}{}{}", if base.contains('?') { '&' } else { '?' }, q.join("&"))
}

/// Returns the URL of the implicit grant (RFC 6749 section 4.2): the token comes back in the fragment of the redirect.
/// OAuth 2.1 deprecates it: prefer the code flow.
pub fn implicit_url(
    base: &str,
    app: &OAuthClient,
    redirect_uri: &str,
    scopes: impl IntoIterator<Item = &'static str>,
    state: &str,
) -> String {
    let mut q = vec![
        "response_type=token".to_owned(),
        format!("client_id={}", percent_encode(&app.id, false)),
        format!("redirect_uri={}", percent_encode(redirect_uri, false)),
        format!("state={}", percent_encode(state, false)),
    ];
    q.extend(scope_field(scopes));
    format!("{base}{}{}", if base.contains('?') { '&' } else { '?' }, q.join("&"))
}

/// Exchanges an authorization code for a token (RFC 6749 section 4.1.3 with the PKCE verifier).
/// Errors: a transport failure or a non-2xx or undecodable token response.
#[cfg(feature = "pkce")]
pub async fn exchange_code<T: Transport>(
    transport: &T,
    token_url: &str,
    code: &str,
    redirect_uri: &str,
    app: &OAuthClient,
    pkce: &Pkce,
) -> Result<Token, ClientError> {
    let fields = vec![
        "grant_type=authorization_code".to_owned(),
        format!("code={}", percent_encode(code, false)),
        format!("redirect_uri={}", percent_encode(redirect_uri, false)),
        format!("code_verifier={}", percent_encode(&pkce.verifier, false)),
    ];
    token_call(transport, token_url, fields, app).await
}

/// Authorization server metadata: `OpenID` Connect discovery or RFC 8414.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Deserialize)]
#[non_exhaustive]
pub struct AuthMetadata {
    /// `issuer`.
    #[serde(default)]
    pub issuer: String,
    /// `authorization_endpoint`.
    #[serde(default)]
    pub authorization_endpoint: Option<String>,
    /// `token_endpoint`.
    #[serde(default)]
    pub token_endpoint: Option<String>,
    /// `device_authorization_endpoint` (RFC 8628).
    #[serde(default)]
    pub device_authorization_endpoint: Option<String>,
    /// `jwks_uri`.
    #[serde(default)]
    pub jwks_uri: Option<String>,
    /// `scopes_supported`.
    #[serde(default)]
    pub scopes_supported: Vec<String>,
}

/// Fetches authorization server metadata from `url` (an `openIdConnectUrl` or `oauth2MetadataUrl`).
///
/// Errors: a transport failure, a non-2xx or undecodable response, or an `issuer` other than the one that a well-known
/// `url` is built from (RFC 8414 section 3.3, `OpenID` Connect Discovery section 4.3).
pub async fn discover<T: Transport>(transport: &T, url: &str) -> Result<AuthMetadata, ClientError> {
    let mut req = crate::message::new_request("GET", url.to_owned(), vec![])?;
    req.set_header("Accept", "application/json")?;
    let resp = crate::send(transport, req, BODY_LIMIT).await?;
    let (status, body) = (resp.status(), bytes::Bytes::copy_from_slice(resp.body().bytes()));
    let metadata: AuthMetadata = answer(resp)?;
    match issuer_of(url) {
        Some(issuer) if issuer != metadata.issuer => Err(ClientError::Decode {
            status: Some(status),
            message: format!("the issuer is not `{issuer}`, which the URL of the metadata is built from"),
            body,
            pointer: "/issuer".to_owned(),
        }),
        _ => Ok(metadata),
    }
}

/// Returns the issuer that a well-known metadata URL is built from: `OpenID` Connect appends its path to the issuer, and
/// RFC 8414 puts it between the host and the path of the issuer.
fn issuer_of(url: &str) -> Option<String> {
    if let Some(issuer) = url.strip_suffix("/.well-known/openid-configuration") {
        return Some(issuer.to_owned());
    }
    let (origin, path) = url.split_once("/.well-known/oauth-authorization-server")?;
    Some(format!("{origin}{path}"))
}

/// Returns a token from the `OAuth2` client credentials grant (RFC 6749 section 4.4). The grant is for a client
/// with a secret.
/// Errors: a transport failure or a non-2xx or undecodable token response.
pub async fn exchange_client_credentials<T: Transport>(
    transport: &T,
    token_url: &str,
    app: &OAuthClient,
    scopes: impl IntoIterator<Item = &'static str>,
) -> Result<Token, ClientError> {
    let mut fields = vec!["grant_type=client_credentials".to_owned()];
    fields.extend(scope_field(scopes));
    token_call(transport, token_url, fields, app).await
}

/// A device authorization response (RFC 8628 section 3.2). Show `user_code` and
/// `verification_uri` to the user. Then wait for the token with [`exchange_device_access_token`]. Its `Debug` hides the device code.
#[derive(Clone, PartialEq, Eq, serde::Deserialize)]
#[non_exhaustive]
pub struct DeviceCode {
    /// Code the client polls with.
    pub device_code: String,
    /// Code the user types at `verification_uri`.
    pub user_code: String,
    /// Where the user goes to approve.
    pub verification_uri: String,
    /// `verification_uri` with the user code filled in if the server offers it.
    #[serde(default)]
    pub verification_uri_complete: Option<String>,
    /// Seconds until the codes expire.
    pub expires_in: u64,
    /// Seconds to wait between polls (default 5).
    #[serde(default = "default_interval")]
    pub interval: u64,
}

impl fmt::Debug for DeviceCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceCode")
            .field("device_code", &HIDDEN)
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .field("verification_uri_complete", &self.verification_uri_complete)
            .field("expires_in", &self.expires_in)
            .field("interval", &self.interval)
            .finish()
    }
}

/// Seconds between device-flow polls when the server gives none (RFC 8628 section 3.2).
const DEFAULT_INTERVAL: u64 = 5;

/// Seconds a `slow_down` adds to the interval (RFC 8628 section 3.5).
const SLOW_DOWN: std::time::Duration = std::time::Duration::from_secs(5);

const fn default_interval() -> u64 {
    DEFAULT_INTERVAL
}

/// One poll of the device token endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DevicePoll {
    /// The user approved: here is the token.
    Ready(Token),
    /// Not approved yet: poll again after `interval` seconds.
    Pending,
    /// Polling too fast. Add 5 seconds to `interval` and then poll again.
    SlowDown,
}

/// Starts the `OAuth2` device authorization grant (RFC 8628 section 3.1).
/// Errors: a transport failure or a non-2xx or undecodable response.
pub async fn exchange_device_code<T: Transport>(
    transport: &T,
    device_url: &str,
    app: &OAuthClient,
    scopes: impl IntoIterator<Item = &'static str>,
) -> Result<DeviceCode, ClientError> {
    let mut form = vec![format!("client_id={}", percent_encode(&app.id, false))];
    form.extend(scope_field(scopes));
    let request = token_request(device_url, &form)?;
    let resp = crate::send(transport, request, BODY_LIMIT).await?;
    answer(resp)
}

/// An `OAuth2` error response (RFC 6749 section 5.2).
#[derive(serde::Deserialize)]
struct OAuthError {
    error: String,
}

/// Polls the token endpoint for a device code until the user approves (RFC 8628 section 3.4).
///
/// It waits the `interval` of the code before each poll, plus `SLOW_DOWN` after each `slow_down`.
/// Errors: a transport failure, a denied or expired code or an undecodable response.
pub async fn exchange_device_access_token<T: Transport>(
    transport: &T,
    token_url: &str,
    app: &OAuthClient,
    code: &DeviceCode,
) -> Result<Token, ClientError> {
    let mut wait = std::time::Duration::from_secs(code.interval);
    loop {
        crate::transport::sleep(wait).await;
        match device_token(transport, token_url, app, &code.device_code).await? {
            DevicePoll::Ready(token) => return Ok(token),
            DevicePoll::Pending => {}
            DevicePoll::SlowDown => wait += SLOW_DOWN,
        }
    }
}

/// Polls the token endpoint once for a device code (RFC 8628 section 3.4).
/// Errors: a transport failure, a denied or expired code or an undecodable response.
async fn device_token<T: Transport>(
    transport: &T,
    token_url: &str,
    app: &OAuthClient,
    device_code: &str,
) -> Result<DevicePoll, ClientError> {
    let form = [
        format!("grant_type={}", percent_encode("urn:ietf:params:oauth:grant-type:device_code", false)),
        format!("device_code={}", percent_encode(device_code, false)),
        format!("client_id={}", percent_encode(&app.id, false)),
    ];
    let request = token_request(token_url, &form)?;
    let resp = crate::send(transport, request, BODY_LIMIT).await?;
    let (head, body) = resp.into_parts();
    let status = head.status.as_u16();
    if head.status.is_success() {
        return json_decode(Some(status), body.bytes()).map(DevicePoll::Ready);
    }
    match crate::value::json::from_slice::<OAuthError>(body.bytes()).map(|e| e.error).as_deref() {
        Ok("authorization_pending") => Ok(DevicePoll::Pending),
        Ok("slow_down") => Ok(DevicePoll::SlowDown),
        _ => {
            Err(ClientError::UnexpectedStatus { status: head.status, headers: head.headers, body: body.into_parts().0 })
        }
    }
}

/// Returns a form POST to a token endpoint that accepts JSON back.
fn token_request(url: &str, form: &[String]) -> Result<Request, ClientError> {
    let mut req = crate::message::new_request("POST", url.to_owned(), vec![])?;
    req.set_header("Accept", "application/json")?;
    req.set_body("application/x-www-form-urlencoded", form.join("&"));
    Ok(req)
}

/// Returns the JSON of a `2xx` answer of an authorization server.
fn answer<R: serde::de::DeserializeOwned>(resp: Response) -> Result<R, ClientError> {
    let status = resp.status();
    if !status.is_success() {
        let (head, body) = resp.into_parts();
        return Err(ClientError::UnexpectedStatus { status, headers: head.headers, body: body.into_parts().0 });
    }
    json_decode(Some(status.as_u16()), resp.body().bytes())
}

#[cfg(test)]
mod tests {
    /// The `Debug` of each type with a secret, as a log line shows it, holds none of the secrets.
    #[test]
    fn debug_hides_the_secrets() {
        let token = Token {
            access_token: "at-secret".into(),
            token_type: "Bearer".into(),
            expires_in: Some(60),
            refresh_token: Some("rt-secret".into()),
            scope: None,
        };
        let device: DeviceCode = serde_json::from_str(
            r#"{"device_code": "dc-secret", "user_code": "WDJB", "verification_uri": "https://x", "expires_in": 9}"#,
        )
        .unwrap();
        #[cfg(feature = "pkce")]
        assert!(!format!("{:?}", Pkce::from_verifier(&"v".repeat(43))).contains(&"v".repeat(43)));
        let app = OAuthClient::new("web-shop").with_secret("cs-secret");
        assert_eq!(app.id(), "web-shop");
        let shown = format!("{token:?} {device:?} {app:?}");
        assert!(!shown.contains("-secret") && shown.contains("Bearer") && shown.contains("WDJB"), "{shown}");
    }

    use assert_matches::assert_matches;

    use super::*;

    #[cfg(feature = "pkce")]
    #[test]
    fn the_challenge_is_the_one_rfc_7636_gives_for_its_verifier() {
        let pkce = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(pkce.challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[cfg(feature = "pkce")]
    #[test]
    fn the_authorization_url_carries_every_rfc_6749_and_pkce_field() {
        let pkce = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(
            authorization_url(
                "https://id.example/auth",
                &OAuthClient::new("app 1"),
                "https://app.example/cb",
                ["read", "write"],
                "s/1",
                &pkce
            ),
            "https://id.example/auth?response_type=code&client_id=app%201&redirect_uri=https%3A%2F%2Fapp.example%2Fcb\
             &state=s%2F1&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256\
             &scope=read%20write"
        );
        assert_eq!(
            authorization_url("https://id.example/auth?tenant=t", &OAuthClient::new("a"), "r", [], "s", &pkce),
            "https://id.example/auth?tenant=t&response_type=code&client_id=a&redirect_uri=r&state=s\
             &code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256",
            "a base with a query gets `&`, and no scopes means no `scope`"
        );
    }

    /// A metadata endpoint that answers `status` with `body`. It first checks the request that `discover` sends.
    fn metadata(status: u16, body: &'static str) -> impl Transport {
        tower::service_fn(move |req: Request| {
            assert_eq!(
                (req.method().as_str(), req.uri().to_string().as_str()),
                ("GET", "https://id.example/.well-known/openid-configuration")
            );
            assert_eq!(req.header("accept").as_deref(), Some("application/json"));
            let resp = crate::message::body_response(crate::status::status_of(status), "application/json", body);
            std::future::ready(Ok::<_, std::convert::Infallible>(resp))
        })
    }

    #[test]
    fn a_well_known_url_gives_its_issuer() {
        let issuer = |url| issuer_of(url);
        assert_eq!(
            issuer("https://id.example/eu/.well-known/openid-configuration").as_deref(),
            Some("https://id.example/eu")
        );
        assert_eq!(
            issuer("https://id.example/.well-known/oauth-authorization-server/eu").as_deref(),
            Some("https://id.example/eu")
        );
        assert_eq!(issuer("https://id.example/metadata.json"), None);
    }

    #[test]
    fn discover_reads_the_metadata_document() {
        let url = "https://id.example/.well-known/openid-configuration";
        let body = r#"{"issuer":"https://id.example","token_endpoint":"https://id.example/token","scopes_supported":["openid"],"extra":1}"#;
        let got = crate::block_on(discover(&metadata(200, body), url)).unwrap();
        assert_eq!(
            got,
            AuthMetadata {
                issuer: "https://id.example".to_owned(),
                token_endpoint: Some("https://id.example/token".to_owned()),
                scopes_supported: vec!["openid".to_owned()],
                ..AuthMetadata::default()
            }
        );
        let other = r#"{"issuer":"https://evil.example","token_endpoint":"https://evil.example/token"}"#;
        let impostor = crate::block_on(discover(&metadata(200, other), url));
        assert_matches!(impostor, Err(ClientError::Decode { ref pointer, .. }) if pointer == "/issuer", "{impostor:?}");
        let missing = crate::block_on(discover(&metadata(404, "{}"), url));
        assert_matches!(
            missing,
            Err(ClientError::UnexpectedStatus { status: http::StatusCode::NOT_FOUND, .. }),
            "{missing:?}"
        );
    }

    #[test]
    fn the_implicit_url_asks_for_a_token() {
        assert_eq!(
            implicit_url("https://id.example/auth", &OAuthClient::new("a"), "https://app.example/cb", ["read"], "s"),
            "https://id.example/auth?response_type=token&client_id=a&redirect_uri=https%3A%2F%2Fapp.example%2Fcb&state=s\
             &scope=read"
        );
        assert_eq!(
            implicit_url("https://id.example/auth?x=1", &OAuthClient::new("a"), "r", [], "s"),
            "https://id.example/auth?x=1&response_type=token&client_id=a&redirect_uri=r&state=s"
        );
    }

    /// RFC 8628 section 3.2: a client waits 5 seconds between polls when the server gives no interval.
    #[test]
    fn a_device_code_polls_every_5_seconds_by_default() {
        let code: DeviceCode = serde_json::from_str(
            r#"{"device_code": "d", "user_code": "u", "verification_uri": "https://example.com", "expires_in": 600}"#,
        )
        .unwrap();
        assert_eq!(code.interval, 5);
    }

    /// The `Authorization` and the form of each request a test endpoint received.
    type Sent = std::sync::Arc<std::sync::Mutex<Vec<(Option<String>, String)>>>;

    /// A token endpoint that answers `status` with `body` and keeps the `Authorization` and the form of each request.
    fn endpoint(status: u16, body: &'static str) -> (impl Transport, Sent) {
        let sent = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let kept = sent.clone();
        let transport = tower::service_fn(move |req: Request| {
            let form = String::from_utf8_lossy(req.body().bytes()).into_owned();
            kept.lock().unwrap().push((req.header("authorization").map(|a| a.to_string()), form));
            let resp = crate::message::body_response(crate::status::status_of(status), "application/json", body);
            std::future::ready(Ok::<_, std::convert::Infallible>(resp))
        });
        (transport, sent)
    }

    const TOKEN: &str = r#"{"access_token": "at", "token_type": "Bearer"}"#;

    /// The password grant sends the user's credentials in the form. Without a secret the client ID goes there too,
    /// with one it is HTTP basic auth.
    #[test]
    fn the_password_grant_sends_the_client_in_the_form_or_as_basic_auth() {
        let (transport, sent) = endpoint(200, TOKEN);
        let grant = |secret| exchange_password(&transport, "https://id.example/token", "ann", "p&w", secret, ["read"]);
        let (public, confidential) = (OAuthClient::new("app"), OAuthClient::new("app").with_secret("s"));
        assert_eq!(crate::block_on(grant(&public)).unwrap().access_token, "at");
        crate::block_on(grant(&confidential)).unwrap();
        let fields = "grant_type=password&username=ann&password=p%26w&scope=read";
        assert_eq!(
            *sent.lock().unwrap(),
            [(None, format!("{fields}&client_id=app")), (Some("Basic YXBwOnM=".to_owned()), fields.to_owned())]
        );
    }

    /// A server that never rotates the refresh token answers each renewal with an access token alone. Each renewal
    /// sends the refresh token of the sign-in.
    #[test]
    fn three_renewals_pass_against_a_server_that_never_rotates_the_refresh_token() {
        let (transport, sent) = endpoint(200, r#"{"access_token": "at", "expires_in": 0}"#);
        let signed_in = Token {
            access_token: "at".into(),
            token_type: "Bearer".into(),
            expires_in: Some(0),
            refresh_token: Some("rt".into()),
            scope: None,
        };
        let source = refreshing(transport, "https://id.example/token", OAuthClient::new("app"), signed_in);
        for _ in 0..3 {
            crate::block_on(crate::TokenSource::<()>::token(&source, ())).unwrap();
        }
        let form = (None, "grant_type=refresh_token&refresh_token=rt&client_id=app".to_owned());
        assert_eq!(*sent.lock().unwrap(), [form.clone(), form.clone(), form]);
    }

    /// The client credentials grant always authenticates the client by HTTP basic auth.
    #[test]
    fn client_credentials_authenticate_by_basic_auth() {
        let (transport, sent) = endpoint(200, TOKEN);
        crate::block_on(exchange_client_credentials(
            &transport,
            "https://id.example/token",
            &OAuthClient::new("app").with_secret("s"),
            [],
        ))
        .unwrap();
        assert_eq!(
            *sent.lock().unwrap(),
            [(Some("Basic YXBwOnM=".to_owned()), "grant_type=client_credentials".to_owned())]
        );
    }

    /// The device flow starts with the client ID and its scopes, then each poll says whether to wait, slow down or
    /// take the token. Any other error ends it.
    #[test]
    fn a_device_poll_waits_slows_down_or_ends() {
        let (transport, sent) =
            endpoint(200, r#"{"device_code": "d", "user_code": "u", "verification_uri": "v", "expires_in": 9}"#);
        let code = crate::block_on(exchange_device_code(
            &transport,
            "https://id.example/device",
            &OAuthClient::new("app"),
            ["read", "write"],
        ));
        assert_eq!(code.unwrap().device_code, "d");
        assert_eq!(*sent.lock().unwrap(), [(None, "client_id=app&scope=read%20write".to_owned())]);
        let poll = |status, body| {
            let (transport, sent) = endpoint(status, body);
            let poll =
                crate::block_on(device_token(&transport, "https://id.example/token", &OAuthClient::new("app"), "d"));
            let form = sent.lock().unwrap().pop().map(|(_, form)| form);
            assert_eq!(
                form.as_deref(),
                Some("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code&device_code=d&client_id=app")
            );
            poll
        };
        assert_matches!(poll(200, TOKEN), Ok(DevicePoll::Ready(_)));
        assert_matches!(poll(400, r#"{"error": "authorization_pending"}"#), Ok(DevicePoll::Pending));
        assert_matches!(poll(400, r#"{"error": "slow_down"}"#), Ok(DevicePoll::SlowDown));
        assert_matches!(
            poll(400, r#"{"error": "expired_token"}"#),
            Err(ClientError::UnexpectedStatus { status: http::StatusCode::BAD_REQUEST, .. })
        );
    }

    mod slow {
        use super::*;

        /// After a `slow_down` the device flow waits 5 seconds more before it polls again (RFC 8628 section 3.5).
        #[test]
        fn a_slow_down_waits_five_seconds_more() {
            use std::sync::atomic::{AtomicUsize, Ordering};
            let polls = std::sync::Arc::new(AtomicUsize::new(0));
            let seen = std::sync::Arc::clone(&polls);
            let transport = tower::service_fn(move |_: Request| {
                let (status, body) = if seen.fetch_add(1, Ordering::Relaxed) == 0 {
                    (400, r#"{"error":"slow_down"}"#)
                } else {
                    (200, r#"{"access_token":"at","token_type":"Bearer"}"#)
                };
                let resp = crate::message::body_response(crate::status::status_of(status), "application/json", body);
                std::future::ready(Ok::<_, std::convert::Infallible>(resp))
            });
            let code: DeviceCode = serde_json::from_str(
                    r#"{"device_code": "dc", "user_code": "U", "verification_uri": "https://x", "expires_in": 9, "interval": 0}"#,
                )
                .unwrap();
            let started = std::time::Instant::now();
            let app = OAuthClient::new("app");
            assert!(
                crate::block_on(exchange_device_access_token(&transport, "https://id.example/token", &app, &code))
                    .is_ok()
            );
            assert_eq!(polls.load(Ordering::Relaxed), 2);
            assert!(started.elapsed() >= SLOW_DOWN);
        }
    }
}
