//! The storefront of the honey shop, with the snippets that the book quotes from it.

use argon2::Argon2;
use argon2::password_hash::{PasswordHasher as _, PasswordVerifier as _, phc::PasswordHash};
use base64::Engine as _;
use honig::http::{HeaderValue, StatusCode};
use rust_decimal::Decimal;
use sha2::Digest as _;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use e2e::v32_storefront::api::{self, operations as ops, server::AccountScope, types};

mod oauth;

// ANCHOR: accounts
/// Each credential is stored as its SHA-256.
struct Storefront {
    apps: BTreeMap<[u8; 32], String>,
    /// The ID of an account is its index.
    accounts: Mutex<Vec<StoredAccount>>,
    sessions: Mutex<BTreeMap<[u8; 32], Shopper>>,
    tokens: BTreeMap<[u8; 32], Token>,
    orders: Mutex<Orders>,
}

/// The orders by ID. IDs count up from 0 and are never reused.
#[derive(Default)]
struct Orders {
    next_id: i64,
    by_id: BTreeMap<i64, types::Order>,
}

fn digest(credential: &str) -> [u8; 32] {
    sha2::Sha256::digest(credential).into()
}

#[derive(Clone)]
struct Shopper {
    /// The account of the app that the shopper signed in to.
    account: String,
    session: [u8; 32],
}

struct Token {
    owner: String,
    scopes: Vec<AccountScope>,
}
// ANCHOR_END: accounts

// ANCHOR: stored-account
struct StoredAccount {
    email: honig::EmailStr,
    password_hash: String,
}
// ANCHOR_END: stored-account

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, api::ApiError> {
    mutex.lock().map_err(|_| internal("a lock is poisoned"))
}

/// The client gets a fixed message. The cause goes to the log.
fn internal(cause: impl std::fmt::Display) -> api::ApiError {
    tracing::error!(%cause, "the storefront failed");
    api::ApiError::from(honig::Problem::new(StatusCode::INTERNAL_SERVER_ERROR, "the storefront is unavailable"))
}

// ANCHOR: session-token
fn session_token() -> Result<String, api::ApiError> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(internal)?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

fn session_cookie(token: &str, max_age: u32) -> api::SetCookie {
    api::SetCookie::new(format!("session={token}; Max-Age={max_age}; Path=/; HttpOnly; Secure; SameSite=Lax"))
}
// ANCHOR_END: session-token

// ANCHOR: prices
/// The price of one jar in euros.
fn price(sku: &str) -> Option<Decimal> {
    match sku.split('-').next()? {
        "ACA" => Some(Decimal::new(890, 2)),
        "CHE" => Some(Decimal::new(750, 2)),
        _ => None,
    }
}

fn total(cart: &types::Cart) -> Result<honig::DecimalStr, api::ApiError> {
    let mut total = Decimal::ZERO;
    for item in cart.items.as_ref() {
        let price = price(item.sku.as_str()).ok_or_else(|| {
            api::ApiError::from(honig::Problem::new(StatusCode::UNPROCESSABLE_ENTITY, "the shop sells no such jar"))
        })?;
        total += price * Decimal::from(item.quantity.get());
    }
    Ok(honig::DecimalStr::try_from(total.to_string())?)
}
// ANCHOR_END: prices

// ANCHOR: deal-price
/// What one jar costs with the deal, rounded to the cent.
fn deal_price(deal: &types::Deal) -> Result<Decimal, rust_decimal::Error> {
    let price: Decimal = deal.price.as_str().parse()?;
    let factor = Decimal::from(100 - deal.percent_off.get()) / Decimal::ONE_HUNDRED;
    Ok((price * factor).round_dp(2))
}
// ANCHOR_END: deal-price

impl Storefront {
    /// One app, a session of its account, a session of another account, and one token per set of permissions.
    fn new() -> Self {
        let token = |scopes: &[AccountScope]| Token { owner: "ann".to_owned(), scopes: scopes.to_vec() };
        let tokens = [
            ("read", token(&[AccountScope::OrdersRead])),
            ("write", token(&[AccountScope::OrdersWrite])),
            ("none", token(&[])),
        ];
        let session = |token: &str, account: &str| {
            (digest(token), Shopper { account: account.to_owned(), session: digest(token) })
        };
        Self {
            apps: BTreeMap::from([(digest("k-web"), "honey".to_owned())]),
            accounts: Mutex::new(vec![]),
            sessions: Mutex::new(BTreeMap::from([session("s-ann", "honey"), session("s-other", "wax")])),
            tokens: tokens.into_iter().map(|(text, token)| (digest(text), token)).collect(),
            orders: Mutex::default(),
        }
    }
}

impl api::Api for Storefront {
    type App = String;
    type Session = Shopper;
    type Account = String;

    // ANCHOR: problem-instance
    fn error_response(rejection: api::Rejection) -> api::Response {
        let mut problem = rejection.problem();
        problem.instance =
            rejection.headers.get("x-request-id").and_then(|id| id.to_str().ok()).map(|id| format!("urn:request:{id}"));
        problem.into_response()
    }
    // ANCHOR_END: problem-instance

    async fn verify_app(&self, key: &str, _: &api::Request) -> Result<Option<String>, api::ApiError> {
        Ok(self.apps.get(&digest(key)).cloned())
    }

    // ANCHOR: verify-session
    async fn verify_session(&self, cookie: &str, _: &api::Request) -> Result<Option<Shopper>, api::ApiError> {
        Ok(lock(&self.sessions)?.get(&digest(cookie)).cloned())
    }
    // ANCHOR_END: verify-session

    // ANCHOR: scopes
    async fn verify_account(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<String, AccountScope>>, api::ApiError> {
        let found = self.tokens.get(&digest(token));
        Ok(found.map(|token| api::Granted { value: token.owner.clone(), scopes: token.scopes.clone() }))
    }
    // ANCHOR_END: scopes

    // ANCHOR: sign-up
    async fn create_account(
        &self,
        params: ops::create_account::Params,
        _: &api::Context<'_>,
    ) -> ops::create_account::Result {
        let types::AccountRequest { email, password } = params.body;
        if lock(&self.accounts)?.iter().any(|account| account.email == email) {
            return Ok(ops::create_account::Response::Conflict);
        }
        let hashing = tokio::task::spawn_blocking(move || {
            Argon2::default().hash_password(password.as_str().as_bytes()).map(|hash| hash.to_string())
        });
        let password_hash = hashing.await.map_err(internal)?.map_err(internal)?;
        let mut accounts = lock(&self.accounts)?;
        let id = i64::try_from(accounts.len()).unwrap_or(i64::MAX);
        accounts.push(StoredAccount { email: email.clone(), password_hash });
        Ok(ops::create_account::Response::Created(types::Account { id, email }))
    }
    // ANCHOR_END: sign-up

    // ANCHOR: sign-in
    async fn sign_in(
        &self,
        params: ops::sign_in::Params,
        app: ops::sign_in::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::sign_in::Result {
        let types::Credentials { email, password } = params.body;
        let stored = lock(&self.accounts)?.iter().find(|a| a.email == email).map(|a| a.password_hash.clone());
        let Some(stored) = stored else {
            return Ok(ops::sign_in::Response::Unauthorized);
        };
        let verifying = tokio::task::spawn_blocking(move || {
            let hash = PasswordHash::new(&stored)?;
            Argon2::default().verify_password(password.as_str().as_bytes(), &hash)
        });
        if verifying.await.map_err(internal)?.is_err() {
            return Ok(ops::sign_in::Response::Unauthorized);
        }
        let token = session_token()?;
        let shopper = Shopper { account: app.clone(), session: digest(&token) };
        lock(&self.sessions)?.insert(shopper.session, shopper);
        Ok(ops::sign_in::Response::NoContent { set_cookie: session_cookie(&token, 86_400) })
    }
    // ANCHOR_END: sign-in

    // ANCHOR: sign-out
    async fn sign_out(
        &self,
        _: ops::sign_out::Params,
        shopper: ops::sign_out::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::sign_out::Result {
        lock(&self.sessions)?.remove(&shopper.session);
        Ok(ops::sign_out::Response::NoContent { set_cookie: session_cookie("", 0) })
    }
    // ANCHOR_END: sign-out

    // ANCHOR: deals
    async fn list_deals(
        &self,
        _: ops::list_deals::Params,
        security: ops::list_deals::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::list_deals::Result {
        let percent_off = match &security {
            ops::list_deals::Security::Anonymous => 10,
            ops::list_deals::Security::Account(_) => 15,
        };
        let deal = types::Deal::builder().name("Chestnut honey").price("7.50").percent_off(percent_off).build()?;
        Ok(ops::list_deals::Response::Ok(vec![deal]))
    }
    // ANCHOR_END: deals

    // ANCHOR: checkout
    async fn checkout(
        &self,
        params: ops::checkout::Params,
        security: ops::checkout::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::checkout::Result {
        // The key of the app and the session of the shopper must belong to one account.
        let ops::checkout::Security::AppAndSession(app, shopper) = &security;
        if *app != shopper.account {
            return Err(api::ApiError::from(honig::Problem::new(
                StatusCode::UNAUTHORIZED,
                "the key and the session are of two accounts",
            )));
        }
        let jars: i32 = params.body.items.as_ref().iter().map(|item| item.quantity.get()).sum();
        let total = total(&params.body)?;
        let mut orders = lock(&self.orders)?;
        let id = orders.next_id;
        let order = types::Order::builder().id(id).status(types::OrderStatus::Paid).jars(jars).total(total).build()?;
        orders.next_id += 1;
        orders.by_id.insert(id, order.clone());
        Ok(ops::checkout::Response::Created(order))
    }
    // ANCHOR_END: checkout

    async fn list_orders(
        &self,
        _: ops::list_orders::Params,
        _: ops::list_orders::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::list_orders::Result {
        Ok(ops::list_orders::Response::Ok(lock(&self.orders)?.by_id.values().cloned().collect()))
    }

    async fn cancel_order(
        &self,
        params: ops::cancel_order::Params,
        _: ops::cancel_order::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::cancel_order::Result {
        lock(&self.orders)?.by_id.remove(&params.order_id);
        Ok(ops::cancel_order::Response::NoContent)
    }

    async fn set_gift_note(
        &self,
        _: ops::set_gift_note::Params,
        _: ops::set_gift_note::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::set_gift_note::Result {
        Ok(ops::set_gift_note::Response::NoContent)
    }
}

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
    assert_eq!(json(&anonymous), serde_json::json!([{"name": "Chestnut honey", "price": "7.50", "percentOff": 10}]));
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
    assert_eq!(json(&order), serde_json::json!({"id": 0, "status": "paid", "jars": 3, "total": "25.30"}));
    let app_only = Creds { app: Some("k-web"), ..Creds::default() };
    assert_eq!(send("POST", "/checkout", app_only, Some(CART)).status(), 401, "both credentials are required");
    let other_account = Creds { app: Some("k-web"), session: Some("s-other"), ..Creds::default() };
    assert_eq!(send("POST", "/checkout", other_account, Some(CART)).status(), 401, "two accounts");
}

#[test]
fn a_cancelled_order_keeps_its_id() {
    let service = api::Server::new(Storefront::new()).into_service();
    let both = Creds { app: Some("k-web"), session: Some("s-ann"), ..Creds::default() };
    let checkout =
        || json(&honig::block_on(service.handle(request("POST", "/checkout", both, Some(CART)))))["id"].clone();
    assert_eq!((checkout(), checkout()), (0.into(), 1.into()));
    let write = Creds { token: Some("write"), ..Creds::default() };
    assert_eq!(honig::block_on(service.handle(request("DELETE", "/orders/0", write, None))).status(), 204);
    assert_eq!(checkout(), 2, "the ID of a cancelled order is not given again");
}

#[test]
fn a_cart_with_an_invalid_sku_never_reaches_the_handler() {
    let both = Creds { app: Some("k-web"), session: Some("s-ann"), ..Creds::default() };
    let refused = send("POST", "/checkout", both, Some(r#"{"items": [{"sku": "acacia", "quantity": 1}]}"#));
    assert_eq!(refused.status(), 400);
    assert_eq!(json(&refused)["errors"][0]["pointer"], "#/items/0/sku");
    let unknown = send("POST", "/checkout", both, Some(r#"{"items": [{"sku": "LIN-0500", "quantity": 1}]}"#));
    assert_eq!(unknown.status(), 422, "a valid SKU of a honey that the shop does not sell");
}

#[test]
fn a_total_and_a_deal_lose_no_cent() {
    let cart: types::Cart = serde_json::from_str(CART).unwrap();
    assert_eq!(total(&cart).unwrap().as_str(), "25.30");
    let deal = types::Deal::builder().name("Chestnut honey").price("7.50").percent_off(15).build().unwrap();
    assert_eq!(deal_price(&deal).unwrap().to_string(), "6.38");
    let refused = serde_json::from_str::<types::Deal>(r#"{"name": "x", "price": "7,50", "percentOff": 10}"#);
    assert!(refused.is_err(), "a price that is no decimal does not decode");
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

#[tokio::test]
async fn an_account_signs_up_signs_in_buys_and_signs_out() {
    let service = api::Server::new(Storefront::new()).into_service();
    let app = Creds { app: Some("k-web"), ..Creds::default() };
    let ann = r#"{"email": "ann@example.com", "password": "a long passphrase"}"#;

    let created = service.handle(request("POST", "/accounts", Creds::default(), Some(ann))).await;
    assert_eq!(created.status(), 201);
    assert_eq!(json(&created), serde_json::json!({"id": 0, "email": "ann@example.com"}), "no password comes back");
    let again = service.handle(request("POST", "/accounts", Creds::default(), Some(ann))).await;
    assert_eq!(again.status(), 409);
    let short = r#"{"email": "bob@example.com", "password": "short"}"#;
    assert_eq!(service.handle(request("POST", "/accounts", Creds::default(), Some(short))).await.status(), 400);

    let wrong = r#"{"email": "ann@example.com", "password": "another passphrase"}"#;
    assert_eq!(service.handle(request("POST", "/session", app, Some(wrong))).await.status(), 401);
    let nobody = r#"{"email": "bob@example.com", "password": "a long passphrase"}"#;
    assert_eq!(service.handle(request("POST", "/session", app, Some(nobody))).await.status(), 401);
    assert_eq!(service.handle(request("POST", "/session", Creds::default(), Some(ann))).await.status(), 401, "no app");

    let signed_in = service.handle(request("POST", "/session", app, Some(ann))).await;
    assert_eq!(signed_in.status(), 204);
    let cookie = signed_in.headers().get("set-cookie").and_then(|v| v.to_str().ok()).unwrap().to_owned();
    assert!(cookie.ends_with("; Max-Age=86400; Path=/; HttpOnly; Secure; SameSite=Lax"), "{cookie}");
    let session = cookie.split(';').next().unwrap().to_owned();

    let with_session = |method: &'static str, path: &str, body: Option<&'static str>| {
        let mut req = request(method, path, app, body);
        req.headers_mut().append("cookie", HeaderValue::try_from(session.clone()).unwrap());
        service.handle(req)
    };
    assert_eq!(with_session("POST", "/checkout", Some(CART)).await.status(), 201);
    let signed_out = with_session("DELETE", "/session", None).await;
    assert_eq!(signed_out.status(), 204);
    assert!(signed_out.headers().get("set-cookie").is_some_and(|v| v.as_bytes().starts_with(b"session=; Max-Age=0")));
    assert_eq!(with_session("POST", "/checkout", Some(CART)).await.status(), 401, "the session has ended");
}

// ANCHOR: optional-rate-limit
/// Anonymous visitors of `/deals` get at most `limit` requests. A sender whose token passed is never limited.
fn limit_anonymous(
    limit: u32,
) -> tower::filter::FilterLayer<impl Fn(api::Request) -> Result<api::Request, api::ApiError> + Clone> {
    let used = Arc::new(std::sync::atomic::AtomicU32::new(0));
    tower::filter::FilterLayer::new(move |req: api::Request| {
        let signed_in = req.extensions().get::<api::Passed<api::server::SchemeValue<Storefront>>>().is_some();
        if !signed_in && used.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= limit {
            return Err(api::ApiError::from(honig::Problem::new(
                StatusCode::TOO_MANY_REQUESTS,
                "sign in for more requests",
            )));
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

#[test]
fn a_problem_carries_the_request_id_as_instance() {
    let service = api::Server::new(Storefront::new()).into_service();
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

/// The answer to a sign-in that carries `lines` as `Set-Cookie`, as a browser reads it when `browser`.
fn signed_in(lines: &'static [&'static str], browser: bool) -> Result<ops::sign_in::Response, api::ClientError> {
    let transport = tower::service_fn(move |_: api::Request| {
        let mut resp = honig::__private::new_response(204);
        for line in lines {
            resp.headers_mut().append("set-cookie", HeaderValue::from_static(line));
        }
        if browser {
            resp.extensions_mut().insert(honig::__private::HidesSetCookie);
        }
        std::future::ready(Ok::<_, std::convert::Infallible>(resp))
    });
    let credentials = types::Credentials {
        email: "ann@example.com".try_into().unwrap(),
        password: "a long passphrase".to_owned().try_into().unwrap(),
    };
    honig::block_on(api::Client::new(transport).with_app("k-web").sign_in(ops::sign_in::Params::new(credentials)))
}

/// A browser stores the session cookie and hides `Set-Cookie` from the page (the Fetch standard). So the client reads
/// the header as hidden, not as missing. Elsewhere every line arrives, one cookie each, though the header is a string.
#[test]
fn a_cookie_that_a_browser_hides_is_hidden_and_every_other_arrives() {
    let ops::sign_in::Response::NoContent { set_cookie } = signed_in(&[], true).unwrap() else { panic!("no 204") };
    assert!(set_cookie.is_hidden());
    let two = signed_in(&["session=s; HttpOnly", "seen=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT"], false);
    let Ok(ops::sign_in::Response::NoContent { set_cookie }) = two else { panic!("{two:?}") };
    assert_eq!(set_cookie.cookies().map(<[String]>::len), Some(2));
    let missing = signed_in(&[], false);
    assert!(
        matches!(&missing, Err(api::ClientError::Decode { message, .. }) if message.ends_with("is required")),
        "{missing:?}"
    );
}
