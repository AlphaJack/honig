//! Security per operation, scope and optionality, offline. An identity provider in memory answers the `verify_` method
//! of each scheme. A fixed table states what each case answers. A reference model of the rules then predicts the
//! server for any operation, any set of credentials and any scopes, and a property test compares the two.
//!
//! The rules: requirements are OR of ANDs. An empty alternative (`{}`) lets an anonymous request in. A credential that
//! the `Api` refuses is 401, also on an operation that accepts anonymous requests. A missing scope is 403. An operation
//! with `security: []` needs nothing.

use e2e::v32_security::api::Problem;
use honig::__private::Requirement;
use honig::__private::body_response;
use honig::__private::new_request;
use honig::__private::unbase64;
use honig::http::{HeaderValue, StatusCode};
use honig::{ClientError, OAuthClient, ReqwestTransport};
use std::sync::{Arc, Mutex};

use e2e::v32_security::api::{
    self,
    operations::{self as ops, Oauth2Scope, OidcScope},
};
use honig::Operation as _;
use proptest::prelude::*;

/// What a handler saw of who sent the request.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen {
    /// An operation without `security`: no sender at all.
    Public,
    /// An operation with an empty alternative and no credential that passed.
    Anonymous,
    /// Who sent the request: the scheme and the account.
    Sender(String),
}

/// What a request gets: the status, and what the handler saw when it ran.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    Ran(Seen),
    Refused(u16),
}

/// The `Authorization` header: one credential at most, of one kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Auth {
    None,
    Bearer(&'static str),
    Basic(&'static str),
}

/// The credentials that a request presents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Creds {
    auth: Auth,
    key: Option<&'static str>,
    query_key: Option<&'static str>,
    session: Option<&'static str>,
    /// What the TLS terminator says of the client certificate (`x-client-verify`).
    cert: Option<&'static str>,
}

const NONE: Creds = Creds { auth: Auth::None, key: None, query_key: None, session: None, cert: None };

/// What the identity provider says of a credential for a scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Verdict {
    Absent,
    Refused,
    Valid { value: String, scopes: Vec<&'static str> },
}

/// The identity provider: the account and scopes that each credential stands for. A token of one scheme is not valid
/// for another, also when both use `Authorization: Bearer`.
///
/// - `bearer`: `b-<sub>`
/// - `oauth`: `o-<scope>+<scope>`, for the client `app`
/// - `oidc`: `i-<scope>+<scope>`, for the user `ann`
/// - `key`, `query_key`, `session`: `k-<sub>`, `q-<sub>`, `s-<sub>`
/// - `login`: `ann:pw`
/// - `cert`: `SUCCESS`
fn verdict(scheme: &str, creds: &Creds) -> Verdict {
    let token = |prefix: &str, sender: &dyn Fn(&str) -> String, scoped: bool| match creds.auth {
        Auth::Bearer(t) => match t.strip_prefix(prefix) {
            Some(rest) if scoped => {
                let scopes = rest.split('+').filter(|s| !s.is_empty()).collect();
                Verdict::Valid { value: sender(rest), scopes }
            }
            Some(rest) => Verdict::Valid { value: sender(rest), scopes: vec![] },
            None => Verdict::Refused,
        },
        Auth::None | Auth::Basic(_) => Verdict::Absent,
    };
    let keyed = |value: Option<&str>, prefix: &str| match value {
        None => Verdict::Absent,
        Some(v) => v
            .strip_prefix(prefix)
            .map_or(Verdict::Refused, |sub| Verdict::Valid { value: format!("{scheme}:{sub}"), scopes: vec![] }),
    };
    match scheme {
        "bearer" => token("b-", &|sub| format!("bearer:{sub}"), false),
        "oauth2" => token("o-", &|_| "oauth2:app".to_owned(), true),
        "oidc" => token("i-", &|_| "oidc:ann".to_owned(), true),
        "api_key" => keyed(creds.key, "k-"),
        "query_key" => keyed(creds.query_key, "q-"),
        "cookie_key" => keyed(creds.session, "s-"),
        "basic" => match creds.auth {
            Auth::Basic("ann:pw") => Verdict::Valid { value: "basic:ann".to_owned(), scopes: vec![] },
            Auth::Basic(_) => Verdict::Refused,
            Auth::None | Auth::Bearer(_) => Verdict::Absent,
        },
        // A mutualTLS scheme has no credential in the request: its method always decides.
        "mtls" if creds.cert == Some("SUCCESS") => Verdict::Valid { value: "mtls:client".to_owned(), scopes: vec![] },
        "mtls" => Verdict::Refused,
        other => panic!("no scheme {other}"),
    }
}

/// The reference model: what the server answers `creds` on an operation with these requirements.
fn expected(requirements: &[&[Requirement]], creds: &Creds) -> Outcome {
    if requirements.is_empty() {
        return Outcome::Ran(Seen::Public);
    }
    let (mut refused, mut lacking) = (false, false);
    'alternative: for alt in requirements.iter().filter(|alt| !alt.is_empty()) {
        let mut values = vec![];
        for (scheme, required) in *alt {
            match verdict(scheme.name(), creds) {
                Verdict::Absent => continue 'alternative,
                Verdict::Refused => {
                    refused = true;
                    continue 'alternative;
                }
                Verdict::Valid { scopes, .. } if !required.iter().all(|s| scopes.contains(s)) => {
                    lacking = true;
                    continue 'alternative;
                }
                Verdict::Valid { value, .. } => values.push(value),
            }
        }
        // The handler of an alternative of several schemes refuses values of two accounts.
        let account = |v: &String| v.split_once(':').map(|(_, id)| id.to_owned());
        if values.iter().any(|v| account(v) != values.first().and_then(account)) {
            return Outcome::Refused(401);
        }
        return Outcome::Ran(values.into_iter().next().map_or(Seen::Anonymous, Seen::Sender));
    }
    if lacking {
        return Outcome::Refused(403);
    }
    if !refused && requirements.iter().any(|alt| alt.is_empty()) {
        return Outcome::Ran(Seen::Anonymous);
    }
    Outcome::Refused(401)
}

/// The server: each `verify_` method asks the identity provider. Each handler records what it saw.
#[derive(Default)]
struct Server {
    seen: Mutex<Option<Seen>>,
    /// The credentials that the handler of `read` found with `credentials`.
    presented: Mutex<Vec<String>>,
}

/// Who a credential belongs to: the account, and the scheme that the credential came with.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Holder {
    scheme: String,
    account: String,
}

impl Holder {
    /// The holder that the identity provider calls `scheme:account`.
    fn of(value: &str) -> Option<Self> {
        let (scheme, account) = value.split_once(':')?;
        Some(Self { scheme: scheme.to_owned(), account: account.to_owned() })
    }

    /// The holder as the identity provider calls it.
    fn text(&self) -> String {
        format!("{}:{}", self.scheme, self.account)
    }
}

impl Server {
    fn record(&self, seen: Seen) {
        if let Ok(mut s) = self.seen.lock() {
            *s = Some(seen);
        }
    }

    fn check(scheme: &str, request: &api::Request) -> Option<String> {
        match verdict(scheme, &creds_of(request)) {
            Verdict::Valid { value, .. } => Some(value),
            Verdict::Absent | Verdict::Refused => None,
        }
    }

    fn scopes<S>(scheme: &str, request: &api::Request, from: fn(&str) -> Option<S>) -> Option<api::Granted<String, S>> {
        match verdict(scheme, &creds_of(request)) {
            Verdict::Valid { value, scopes } => {
                Some(api::Granted::new(value, scopes.into_iter().filter_map(from).collect()))
            }
            Verdict::Absent | Verdict::Refused => None,
        }
    }
}

impl api::Api for Server {
    type Bearer = String;
    type Oauth2 = String;
    type Oidc = String;
    type ApiKey = Holder;
    type QueryKey = String;
    type CookieKey = Holder;
    type Basic = String;
    type Mtls = String;

    async fn verify_bearer(&self, _: &str, request: &api::Request) -> Result<Option<String>, api::ApiError> {
        Ok(Self::check("bearer", request))
    }
    async fn verify_oauth2(
        &self,
        _: &str,
        request: &api::Request,
    ) -> Result<Option<api::Granted<String, Oauth2Scope>>, api::ApiError> {
        Ok(Self::scopes("oauth2", request, Oauth2Scope::from_name))
    }
    async fn verify_oidc(
        &self,
        _: &str,
        request: &api::Request,
    ) -> Result<Option<api::Granted<String, OidcScope>>, api::ApiError> {
        Ok(Self::scopes("oidc", request, OidcScope::from_name))
    }
    async fn verify_api_key(&self, _: &str, request: &api::Request) -> Result<Option<Holder>, api::ApiError> {
        Ok(Self::check("api_key", request).as_deref().and_then(Holder::of))
    }
    async fn verify_query_key(&self, _: &str, request: &api::Request) -> Result<Option<String>, api::ApiError> {
        Ok(Self::check("query_key", request))
    }
    async fn verify_cookie_key(&self, _: &str, request: &api::Request) -> Result<Option<Holder>, api::ApiError> {
        Ok(Self::check("cookie_key", request).as_deref().and_then(Holder::of))
    }
    async fn verify_basic(&self, _: api::Basic<'_>, request: &api::Request) -> Result<Option<String>, api::ApiError> {
        Ok(Self::check("basic", request))
    }
    async fn verify_mtls(&self, request: &api::Request) -> Result<Option<String>, api::ApiError> {
        Ok(Self::check("mtls", request))
    }

    async fn public(&self, _: ops::public::Request) -> Result<ops::public::Response, api::ApiError> {
        self.record(Seen::Public);
        Ok(ops::public::Response::NoContent)
    }
    async fn me(&self, req: ops::me::Request<Self>) -> Result<ops::me::Response, api::ApiError> {
        self.record(Seen::Sender(req.security));
        Ok(ops::me::Response::NoContent)
    }
    async fn list_deals(
        &self,
        req: ops::list_deals::Request<Self>,
    ) -> Result<ops::list_deals::Response, api::ApiError> {
        // The sender is owned, as a handler moves it into a task that outlives the request.
        let sender: ops::list_deals::Security<Self> = req.security;
        self.record(match sender {
            ops::list_deals::Security::Anonymous => Seen::Anonymous,
            ops::list_deals::Security::Bearer(sender) => Seen::Sender(sender),
        });
        Ok(ops::list_deals::Response::NoContent)
    }
    async fn read(&self, req: ops::read::Request<Self>) -> Result<ops::read::Response, api::ApiError> {
        let sender = match &req.security {
            ops::read::Security::Oauth2(account) => account.clone(),
            ops::read::Security::ApiKey(holder) => holder.text(),
        };
        self.record(Seen::Sender(sender));
        *self.presented.lock().unwrap() = api::server::credentials(&req.context).iter().map(shown).collect();
        Ok(ops::read::Response::NoContent)
    }
    async fn write(&self, req: ops::write::Request<Self>) -> Result<ops::write::Response, api::ApiError> {
        self.record(Seen::Sender(req.security));
        Ok(ops::write::Response::NoContent)
    }
    async fn checkout(&self, req: ops::checkout::Request<Self>) -> Result<ops::checkout::Response, api::ApiError> {
        // The key of the app and the session of the shopper must belong to one account.
        let ops::checkout::Security { api_key: app, cookie_key: shopper } = &req.security;
        if app.account != shopper.account {
            return Err(api::ApiError::from(Problem::new(
                StatusCode::UNAUTHORIZED,
                "the key and the session are of two accounts",
            )));
        }
        self.record(Seen::Sender(app.text()));
        Ok(ops::checkout::Response::NoContent)
    }
    async fn login(&self, req: ops::login::Request<Self>) -> Result<ops::login::Response, api::ApiError> {
        let (ops::login::Security::Basic(sender) | ops::login::Security::QueryKey(sender)) = &req.security;
        self.record(Seen::Sender(sender.clone()));
        Ok(ops::login::Response::NoContent)
    }
    async fn cert(&self, req: ops::cert::Request<Self>) -> Result<ops::cert::Response, api::ApiError> {
        self.record(Seen::Sender(req.security));
        Ok(ops::cert::Response::NoContent)
    }
    async fn oidc(&self, req: ops::oidc::Request<Self>) -> Result<ops::oidc::Response, api::ApiError> {
        self.record(Seen::Sender(req.security));
        Ok(ops::oidc::Response::NoContent)
    }
}

/// A credential with its value: its `Debug` hides the value.
fn shown(credential: &api::server::Credential<'_>) -> String {
    use api::server::Credential;
    match credential {
        Credential::Bearer(v) => format!("Bearer({v})"),
        Credential::Oauth2(v) => format!("Oauth2({v})"),
        Credential::Oidc(v) => format!("Oidc({v})"),
        Credential::Staff(v) => format!("Staff({v})"),
        Credential::ApiKey(v) => format!("ApiKey({v})"),
        Credential::QueryKey(v) => format!("QueryKey({v})"),
        Credential::CookieKey(v) => format!("CookieKey({v})"),
        Credential::Basic { user, password } => format!("Basic({user}:{password})"),
        Credential::Mtls => "Mtls".to_owned(),
    }
}

/// Reads back the credentials that `request` carries, as the identity provider sees them.
fn creds_of(request: &api::Request) -> Creds {
    let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok()).map(leak);
    let auth = match header("authorization") {
        Some(a) => match a.split_once(' ') {
            Some(("Bearer", t)) => Auth::Bearer(t),
            Some(("Basic", b)) => {
                let bytes = unbase64(b).unwrap_or_default();
                Auth::Basic(leak(&String::from_utf8(bytes).unwrap_or_default()))
            }
            _ => Auth::None,
        },
        None => Auth::None,
    };
    let query = request.uri().query().unwrap_or_default();
    let query_key = query.split('&').find_map(|kv| kv.strip_prefix("key=")).map(leak);
    let session = header("cookie").and_then(|c| c.strip_prefix("session=")).map(leak);
    Creds { auth, key: header("x-key"), query_key, session, cert: header("x-client-verify") }
}

/// The few strings of a test case live as long as the test.
fn leak(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

/// The operations of the fixture: (operation, method, path).
const OPS: [(ops::Operation, &str, &str); 9] = [
    (ops::Operation::Public, "GET", "/public"),
    (ops::Operation::Me, "GET", "/me"),
    (ops::Operation::ListDeals, "GET", "/deals"),
    (ops::Operation::Read, "GET", "/read"),
    (ops::Operation::Write, "POST", "/write"),
    (ops::Operation::Checkout, "POST", "/checkout"),
    (ops::Operation::Login, "GET", "/login"),
    (ops::Operation::Cert, "GET", "/cert"),
    (ops::Operation::Oidc, "GET", "/oidc"),
];

/// Sends `creds` to the operation at `path` and returns what the server did.
async fn send(method: &'static str, path: &str, creds: &Creds) -> Outcome {
    let target = creds.query_key.map_or_else(|| path.to_owned(), |k| format!("{path}?key={k}"));
    let mut req = new_request(method, target, vec![]).unwrap();
    let mut set = |name: &'static str, value: String| {
        req.headers_mut().append(name, HeaderValue::try_from(value).unwrap());
    };
    match creds.auth {
        Auth::None => {}
        Auth::Bearer(t) => set("authorization", format!("Bearer {t}")),
        Auth::Basic(login) => set("authorization", format!("Basic {}", honig::__private::base64(login.as_bytes()))),
    }
    if let Some(k) = creds.key {
        set("x-key", k.to_owned());
    }
    if let Some(s) = creds.session {
        set("cookie", format!("session={s}"));
    }
    if let Some(c) = creds.cert {
        set("x-client-verify", c.to_owned());
    }
    let server = Arc::new(Server::default());
    let resp = api::Server::new(Arc::clone(&server)).into_service().handle(req).await;
    let seen = server.seen.lock().unwrap().clone();
    match (resp.status().as_u16(), seen) {
        (204, Some(seen)) => Outcome::Ran(seen),
        (status, None) => Outcome::Refused(status),
        (status, Some(seen)) => panic!("{status} after the handler saw {seen:?}"),
    }
}

fn sender(p: &str) -> Outcome {
    Outcome::Ran(Seen::Sender(p.to_owned()))
}

/// Each rule on the operation that shows it, with the answer stated by hand.
#[tokio::test]
async fn each_rule_answers_as_stated() {
    let bearer = |t| Creds { auth: Auth::Bearer(t), ..NONE };
    let cases: &[(&str, &str, Creds, Outcome)] = &[
        ("GET", "/public", NONE, Outcome::Ran(Seen::Public)),
        ("GET", "/public", bearer("garbage"), Outcome::Ran(Seen::Public)),
        ("GET", "/me", NONE, Outcome::Refused(401)),
        ("GET", "/me", bearer("b-ann"), sender("bearer:ann")),
        ("GET", "/me", bearer("o-read"), Outcome::Refused(401)),
        ("GET", "/deals", NONE, Outcome::Ran(Seen::Anonymous)),
        ("GET", "/deals", bearer("b-ann"), sender("bearer:ann")),
        ("GET", "/deals", bearer("forged"), Outcome::Refused(401)),
        ("GET", "/read", bearer("o-read"), sender("oauth2:app")),
        ("GET", "/read", bearer("o-write"), sender("oauth2:app")),
        ("GET", "/read", Creds { key: Some("k-bob"), ..bearer("o-write") }, sender("api_key:bob")),
        ("POST", "/write", bearer("o-read"), Outcome::Refused(403)),
        ("POST", "/write", bearer("o-read+write"), sender("oauth2:app")),
        ("POST", "/checkout", Creds { key: Some("k-bob"), session: Some("s-bob"), ..NONE }, sender("api_key:bob")),
        ("POST", "/checkout", Creds { key: Some("forged"), session: Some("s-bob"), ..NONE }, Outcome::Refused(401)),
        ("POST", "/checkout", Creds { key: Some("k-bob"), session: Some("s-eve"), ..NONE }, Outcome::Refused(401)),
        ("POST", "/checkout", Creds { key: Some("k-bob"), ..NONE }, Outcome::Refused(401)),
        ("GET", "/login", Creds { auth: Auth::Basic("ann:pw"), ..NONE }, sender("basic:ann")),
        ("GET", "/login", Creds { auth: Auth::Basic("ann:guess"), ..NONE }, Outcome::Refused(401)),
        (
            "GET",
            "/login",
            Creds { auth: Auth::Basic("ann:guess"), query_key: Some("q-wax"), ..NONE },
            sender("query_key:wax"),
        ),
        ("GET", "/cert", NONE, Outcome::Refused(401)),
        ("GET", "/cert", Creds { cert: Some("SUCCESS"), ..NONE }, sender("mtls:client")),
        ("GET", "/oidc", bearer("i-profile"), sender("oidc:ann")),
        ("GET", "/oidc", bearer("i-email"), Outcome::Refused(403)),
    ];
    for (method, path, creds, want) in cases {
        assert_eq!(&send(method, path, creds).await, want, "{method} {path} with {creds:?}");
        let op = OPS.iter().find(|(_, _, p)| p == path).unwrap().0;
        assert_eq!(&expected(op.op().security, creds), want, "the model on {method} {path} with {creds:?}");
    }
}

fn auth() -> impl Strategy<Value = Auth> {
    prop_oneof![
        Just(Auth::None),
        prop::sample::select(vec!["b-ann", "b-bob", "o-read", "o-write", "o-read+write", "i-profile", "i-email", "x"])
            .prop_map(Auth::Bearer),
        prop::sample::select(vec!["ann:pw", "ann:guess", "bob:pw"]).prop_map(Auth::Basic),
    ]
}

fn value(valid: &'static str) -> impl Strategy<Value = Option<&'static str>> {
    prop::option::of(prop::sample::select(vec![valid, "forged"]))
}

fn creds() -> impl Strategy<Value = Creds> {
    (
        auth(),
        value("k-bob"),
        value("q-wax"),
        value("s-bob"),
        prop::option::of(prop::sample::select(vec!["SUCCESS", "FAILED"])),
    )
        .prop_map(|(auth, key, query_key, session, cert)| Creds { auth, key, query_key, session, cert })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]

    /// Any operation, any credentials: the server answers as the model.
    #[test]
    fn the_server_answers_as_the_model(at in 0..OPS.len(), creds in creds()) {
        let (op, method, path) = OPS[at];
        prop_assert_eq!(honig::block_on(send(method, path, &creds)), expected(op.op().security, &creds), "{} {} with {:?}", method, path, creds);
    }
}

/// A value of a scheme's type that sits in the extensions before the server, a request id stored as `String`, is not
/// the sender: an anonymous request reaches the handler as `Anonymous`.
#[tokio::test]
async fn an_extension_of_a_scheme_type_is_not_the_caller() {
    let mut req = new_request("GET", "/deals".to_owned(), vec![]).unwrap();
    req.extensions_mut().insert("request-id-123".to_owned());
    let server = Arc::new(Server::default());
    let resp = api::Server::new(Arc::clone(&server)).into_service().handle(req).await;
    assert_eq!(resp.status().as_u16(), 204);
    assert_eq!(server.seen.lock().unwrap().clone(), Some(Seen::Anonymous));
}

/// A handler gets the credentials that a `verify_` method accepted. A forged one beside a valid one of another
/// alternative is not among them.
#[tokio::test]
async fn a_handler_gets_only_the_credentials_that_passed() {
    let read = async |creds: Creds| {
        let mut req = new_request("GET", "/read".to_owned(), vec![]).unwrap();
        if let Auth::Bearer(t) = creds.auth {
            req.headers_mut().append("authorization", HeaderValue::try_from(format!("Bearer {t}")).unwrap());
        }
        if let Some(k) = creds.key {
            req.headers_mut().append("x-key", HeaderValue::try_from(k).unwrap());
        }
        let server = Arc::new(Server::default());
        let resp = api::Server::new(Arc::clone(&server)).into_service().handle(req).await;
        let presented = server.presented.lock().unwrap().clone();
        (resp.status().as_u16(), presented)
    };
    let valid_oauth = read(Creds { auth: Auth::Bearer("o-read"), key: Some("forged"), ..NONE }).await;
    assert_eq!(valid_oauth, (204, vec!["Oauth2(o-read)".to_owned()]));
    let valid_key = read(Creds { auth: Auth::Bearer("forged"), key: Some("k-bob"), ..NONE }).await;
    assert_eq!(valid_key, (204, vec!["ApiKey(k-bob)".to_owned()]));
}

/// A scheme with only the password flow signs in and refreshes at its token URL.
#[tokio::test]
async fn a_password_flow_refreshes_at_its_token_url() {
    let transport = tower::service_fn(|req: api::Request| {
        let form = String::from_utf8_lossy(req.body().bytes()).into_owned();
        let access = if form.contains("grant_type=refresh_token") { "renewed" } else { "first" };
        let token = serde_json::json!({"access_token": access, "token_type": "Bearer", "refresh_token": "r-1"});
        let at = req.uri().to_string();
        async move {
            assert_eq!(at, "https://auth.example.com/staff/token");
            Ok::<_, std::convert::Infallible>(body_response(
                StatusCode::OK,
                "application/json",
                token.to_string().into_bytes(),
            ))
        }
    });
    let client = api::Client::new("", transport).unwrap();
    let app = OAuthClient::new("back-office");
    let token = api::oauth::staff::exchange_password(&client, &app, "clerk", "secret").await.unwrap();
    assert_eq!(token.access_token, "first");
    let renewed = api::oauth::staff::exchange_refresh_token(&client, &app, "r-1").await.unwrap();
    assert_eq!(renewed.access_token, "renewed");
}

/// An API key in the query is in the URL of the request, and a transport error leaves that URL out. Its text says
/// `transport error` once.
#[tokio::test]
async fn a_transport_error_leaves_out_the_key_in_the_query() {
    let client = api::Client::new("http://127.0.0.1:9", ReqwestTransport::new()).unwrap();
    let error = client.with_query_key("SECRET-KEY-123").login().await.unwrap_err();
    let text = error.to_string();
    assert!(matches!(error, ClientError::Transport(_)), "{text}");
    assert!(!text.contains("SECRET-KEY-123"), "{text}");
    assert_eq!(text.matches("transport error").count(), 1, "{text}");
}
