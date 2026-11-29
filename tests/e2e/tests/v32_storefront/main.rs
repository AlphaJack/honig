//! The storefront of the honey shop: what a visitor and a shopper do. The book quotes these snippets where the catalog
//! of the tutorial has no such thing: two credentials at once, scopes, an anonymous alternative, a cookie session,
//! the default problem body and a checked constant.

use honig::http::{HeaderValue, StatusCode};
use sha2::Digest as _;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use e2e::v32_storefront::api::{self, operations as ops, server::AccountScope, types};

// ANCHOR: accounts
/// The storefront of the shop. It stores no credential: each one is found by its SHA-256.
struct Storefront {
    /// The account that each app key belongs to.
    apps: BTreeMap<[u8; 32], String>,
    /// The shopper of each session.
    sessions: BTreeMap<[u8; 32], Shopper>,
    /// The owner of each token and what the token may do.
    tokens: BTreeMap<[u8; 32], Token>,
    orders: Mutex<Vec<types::Order>>,
}

/// The SHA-256 of a credential. A lookup by it tells nothing about a stored credential through its duration.
fn digest(credential: &str) -> [u8; 32] {
    sha2::Sha256::digest(credential).into()
}

/// A shopper who signed in.
#[derive(Clone)]
struct Shopper {
    /// The account of the app that the shopper signed in to.
    account: String,
}

struct Token {
    owner: String,
    scopes: Vec<AccountScope>,
}
// ANCHOR_END: accounts

impl Storefront {
    /// The web shop of the account `honey`, a shopper who signed in to it, one who signed in elsewhere, and one token per set of permissions.
    fn new() -> Self {
        let token = |scopes: &[AccountScope]| Token { owner: "ann".to_owned(), scopes: scopes.to_vec() };
        let tokens = [
            ("read", token(&[AccountScope::OrdersRead])),
            ("write", token(&[AccountScope::OrdersWrite])),
            ("none", token(&[])),
        ];
        let shopper = |account: &str| Shopper { account: account.to_owned() };
        Self {
            apps: BTreeMap::from([(digest("k-web"), "honey".to_owned())]),
            sessions: BTreeMap::from([(digest("s-ann"), shopper("honey")), (digest("s-other"), shopper("wax"))]),
            tokens: tokens.into_iter().map(|(text, token)| (digest(text), token)).collect(),
            orders: Mutex::new(vec![]),
        }
    }

    fn orders(&self) -> Result<std::sync::MutexGuard<'_, Vec<types::Order>>, api::ApiError> {
        self.orders.lock().map_err(|_| api::ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "orders lock poisoned"))
    }
}

impl api::Api for Storefront {
    type App = String;
    type Session = Shopper;
    type Account = String;

    async fn verify_app(&self, key: &str, _: &api::Request) -> Result<Option<String>, api::ApiError> {
        Ok(self.apps.get(&digest(key)).cloned())
    }

    async fn verify_session(&self, cookie: &str, _: &api::Request) -> Result<Option<Shopper>, api::ApiError> {
        Ok(self.sessions.get(&digest(cookie)).cloned())
    }

    // ANCHOR: scopes
    /// The owner of the token and the permissions that it grants. `None` for a token that the shop does not know.
    async fn verify_account(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<String, AccountScope>>, api::ApiError> {
        let found = self.tokens.get(&digest(token));
        Ok(found.map(|token| api::Granted { value: token.owner.clone(), scopes: token.scopes.clone() }))
    }
    // ANCHOR_END: scopes

    // ANCHOR: deals
    /// The deals of today. A shopper who signed in gets a better one.
    async fn list_deals(
        &self,
        _: ops::list_deals::Params,
        ctx: &api::Context<'_, ops::list_deals::Security<Self>>,
    ) -> ops::list_deals::Result {
        let percent_off = match &ctx.security {
            ops::list_deals::Security::Anonymous => 10,
            ops::list_deals::Security::Account(_) => 15,
        };
        let deal = types::Deal::builder().name("Chestnut honey").percent_off(percent_off).build()?;
        Ok(ops::list_deals::Response::Ok(vec![deal]))
    }
    // ANCHOR_END: deals

    // ANCHOR: checkout
    async fn checkout(
        &self,
        params: ops::checkout::Params,
        ctx: &api::Context<'_, ops::checkout::Security<Self>>,
    ) -> ops::checkout::Result {
        // The key of the app and the session of the shopper must belong to one account.
        let ops::checkout::Security::AppAndSession(app, shopper) = &ctx.security;
        if *app != shopper.account {
            return Err(api::ApiError::new(StatusCode::UNAUTHORIZED, "the key and the session are of two accounts"));
        }
        let jars = params.body.items.iter().map(|item| item.quantity.get()).sum();
        let mut orders = self.orders()?;
        let id = i64::try_from(orders.len()).unwrap_or(i64::MAX);
        let order = types::Order::new(id, types::OrderStatus::Paid, jars);
        orders.push(order.clone());
        Ok(ops::checkout::Response::Created(order))
    }
    // ANCHOR_END: checkout

    async fn list_orders(
        &self,
        _: ops::list_orders::Params,
        _: &api::Context<'_, ops::list_orders::Security<Self>>,
    ) -> ops::list_orders::Result {
        Ok(ops::list_orders::Response::Ok(self.orders()?.clone()))
    }

    async fn cancel_order(
        &self,
        params: ops::cancel_order::Params,
        _: &api::Context<'_, ops::cancel_order::Security<Self>>,
    ) -> ops::cancel_order::Result {
        self.orders()?.retain(|order| order.id != params.order_id);
        Ok(ops::cancel_order::Response::NoContent)
    }

    async fn set_gift_note(
        &self,
        _: ops::set_gift_note::Params,
        _: &api::Context<'_, ops::set_gift_note::Security<Self>>,
    ) -> ops::set_gift_note::Result {
        Ok(ops::set_gift_note::Response::NoContent)
    }
}

/// The headers of a request: each credential that it presents.
#[derive(Default, Clone, Copy)]
struct Creds {
    token: Option<&'static str>,
    app: Option<&'static str>,
    session: Option<&'static str>,
}

fn request(method: &'static str, path: &str, creds: Creds, body: Option<&'static str>) -> api::Request {
    let mut req = honig::__private::new_request(method, path.to_owned(), vec![]).unwrap();
    let headers = req.headers_mut();
    if let Some(token) = creds.token {
        headers.append("authorization", HeaderValue::try_from(format!("Bearer {token}")).unwrap());
    }
    if let Some(app) = creds.app {
        headers.append("x-app-key", HeaderValue::from_static(app));
    }
    if let Some(session) = creds.session {
        headers.append("cookie", HeaderValue::try_from(format!("session={session}")).unwrap());
    }
    if let Some(body) = body {
        headers.append("content-type", HeaderValue::from_static("application/json"));
        *req.body_mut() = honig::Body::from(body.as_bytes().to_vec());
    }
    req
}

fn send(method: &'static str, path: &str, creds: Creds, body: Option<&'static str>) -> api::Response {
    honig::block_on(api::Server::new(Storefront::new()).into_service().handle(request(method, path, creds, body)))
}

fn json(resp: &api::Response) -> serde_json::Value {
    serde_json::from_slice(resp.body().bytes()).unwrap()
}

const CART: &str = r#"{"items": [{"sku": "ACA-0500", "quantity": 2}, {"sku": "CHE-0250", "quantity": 1}]}"#;

#[test]
fn a_visitor_browses_the_deals_and_an_account_gets_a_better_one() {
    let anonymous = send("GET", "/deals", Creds::default(), None);
    assert_eq!(json(&anonymous), serde_json::json!([{"name": "Chestnut honey", "percentOff": 10}]));
    let signed_in = send("GET", "/deals", Creds { token: Some("none"), ..Creds::default() }, None);
    assert_eq!(json(&signed_in)[0]["percentOff"], 15);
    let forged = send("GET", "/deals", Creds { token: Some("forged"), ..Creds::default() }, None);
    assert_eq!(forged.status(), 401, "a refused token is not an anonymous visitor");
}

#[test]
fn checkout_needs_the_app_and_the_session_of_one_account() {
    let both = Creds { app: Some("k-web"), session: Some("s-ann"), ..Creds::default() };
    let order = send("POST", "/checkout", both, Some(CART));
    assert_eq!(order.status(), 201);
    assert_eq!(json(&order), serde_json::json!({"id": 0, "status": "paid", "jars": 3}));
    let app_only = Creds { app: Some("k-web"), ..Creds::default() };
    assert_eq!(send("POST", "/checkout", app_only, Some(CART)).status(), 401, "both credentials are required");
    let other_account = Creds { app: Some("k-web"), session: Some("s-other"), ..Creds::default() };
    assert_eq!(send("POST", "/checkout", other_account, Some(CART)).status(), 401, "two accounts");
}

#[test]
fn a_cart_with_an_invalid_sku_never_reaches_the_handler() {
    let both = Creds { app: Some("k-web"), session: Some("s-ann"), ..Creds::default() };
    let refused = send("POST", "/checkout", both, Some(r#"{"items": [{"sku": "acacia", "quantity": 1}]}"#));
    assert_eq!(refused.status(), 400);
    assert_eq!(json(&refused)["errors"][0]["pointer"], "#/items/0/sku");
}

#[test]
fn either_permission_lists_the_orders_and_only_one_cancels() {
    let with = |token: &'static str| Creds { token: Some(token), ..Creds::default() };
    assert_eq!(send("GET", "/orders", with("read"), None).status(), 200);
    assert_eq!(send("GET", "/orders", with("write"), None).status(), 200, "the second requirement counts too");
    assert_eq!(send("GET", "/orders", with("none"), None).status(), 403);
    assert_eq!(send("DELETE", "/orders/0", with("write"), None).status(), 204);
    let refused = send("DELETE", "/orders/0", with("read"), None);
    assert_eq!(refused.status(), 403);
    assert_eq!(
        refused.headers().get("www-authenticate").and_then(|v| v.to_str().ok()),
        Some("Bearer error=\"insufficient_scope\", scope=\"orders:write\""),
    );
}

// ANCHOR: optional-rate-limit
/// Anonymous visitors of `/deals` get at most `limit` requests. A sender whose token passed is never limited: the
/// layer runs after the server checked the credentials, so the alternative that passed is in the extensions.
fn limit_anonymous(
    limit: u32,
) -> tower::filter::FilterLayer<impl Fn(api::Request) -> Result<api::Request, api::ApiError> + Clone> {
    let used = Arc::new(std::sync::atomic::AtomicU32::new(0));
    tower::filter::FilterLayer::new(move |req: api::Request| {
        let signed_in = req.extensions().get::<api::Passed<api::server::SchemeValue<Storefront>>>().is_some();
        if !signed_in && used.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= limit {
            return Err(api::ApiError::new(StatusCode::TOO_MANY_REQUESTS, "sign in for more requests"));
        }
        Ok(req)
    })
}
// ANCHOR_END: optional-rate-limit

#[test]
fn anonymous_visitors_are_limited_and_signed_in_ones_are_not() {
    let service = api::Server::new(Storefront::new()).operation_layer(limit_anonymous(2)).into_service();
    let get = |token: Option<&'static str>| {
        let creds = Creds { token, ..Creds::default() };
        honig::block_on(service.handle(request("GET", "/deals", creds, None))).status().as_u16()
    };
    assert_eq!([get(None), get(None), get(None)], [200, 200, 429], "the third anonymous request is over the limit");
    assert_eq!([get(Some("read")), get(Some("read"))], [200, 200], "a signed-in sender is not counted");
}

/// A session cookie that a browser or a cookie store manages: the client sends its key and no cookie of its own, the
/// jar adds the cookie on the way, and `checkout`, which needs both, answers `201`.
#[test]
fn a_cookie_of_the_jar_meets_the_session_requirement() {
    let service = api::Server::new(Storefront::new()).into_service();
    let own = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&own);
    let transport = tower::service_fn(move |mut req: api::Request| {
        *seen.lock().unwrap() = req.headers().get("cookie").cloned();
        req.headers_mut().insert("cookie", HeaderValue::from_static("session=s-ann"));
        let answered = service.handle(req);
        async move { Ok::<_, std::convert::Infallible>(answered.await) }
    });
    // ANCHOR: cookie-jar
    let client = api::Client::new(transport).with_app("k-web").with_session(honig::CookieJar);
    // ANCHOR_END: cookie-jar
    let cart: types::Cart = serde_json::from_str(CART).unwrap();
    let done = honig::block_on(client.checkout(ops::checkout::Params::new(cart))).unwrap();
    assert!(matches!(done, ops::checkout::Response::Created(order) if order.jars == 3));
    assert_eq!(*own.lock().unwrap(), None, "the client sends no cookie of its own");
}

// ANCHOR: problem-instance
/// The default RFC 9457 body, with the request ID of the client as `instance`.
fn with_request_id(rejection: api::Rejection) -> api::Response {
    let mut problem = rejection.problem();
    problem.instance =
        rejection.headers.get("x-request-id").and_then(|id| id.to_str().ok()).map(|id| format!("urn:request:{id}"));
    problem.into_response()
}
// ANCHOR_END: problem-instance

#[test]
fn a_problem_carries_the_request_id_as_instance() {
    let service = api::Server::new(Storefront::new()).error_response(with_request_id).into_service();
    let mut req = request("GET", "/orders", Creds::default(), None);
    req.headers_mut().append("x-request-id", HeaderValue::from_static("7f3a"));
    let resp = honig::block_on(service.handle(req));
    assert_eq!(resp.status().as_u16(), 401);
    assert_eq!(json(&resp)["instance"], "urn:request:7f3a");
}

// ANCHOR: constant
const GIFT_NOTE: types::SetGiftNoteBody =
    types::SetGiftNoteBody::from_static("Enjoy your honey!").expect("a gift note");
// ANCHOR_END: constant

#[test]
fn a_constant_is_checked_when_the_crate_builds() {
    assert_eq!(GIFT_NOTE, "Enjoy your honey!");
    assert!(types::SetGiftNoteBody::from_static("A note that is far longer than forty characters").is_none());
    let with = Creds { token: Some("write"), ..Creds::default() };
    let mut req = request("PUT", "/orders/0/gift-note", with, None);
    *req.body_mut() = honig::Body::from(GIFT_NOTE.as_str().as_bytes().to_vec());
    req.headers_mut().append("content-type", HeaderValue::from_static("text/plain"));
    let stored = honig::block_on(api::Server::new(Storefront::new()).into_service().handle(req));
    assert_eq!(stored.status(), 204);
}
