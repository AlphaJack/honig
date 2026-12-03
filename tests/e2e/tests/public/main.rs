//! The public API of the honey shop, with the snippets that the book quotes from it.

use honig::http::{HeaderValue, StatusCode};
use std::sync::{Arc, Mutex};

use shop::Shop;
use shop::api::public::{self as api, operations as ops, server::AccountScope, types};

mod oauth;
mod orders;

/// Two sessions of the web shop, and one token of an app per set of permissions.
fn shop() -> Shop {
    Shop::default()
        .with_session("s-ann", "c-ann", "ann")
        .with_session("s-bob", "c-bob", "bob")
        .with_grant("read", "ann", &[AccountScope::OrdersRead])
        .with_grant("write", "ann", &[AccountScope::OrdersWrite])
        .with_grant("none", "ann", &[])
}

#[derive(Default, Clone, Copy)]
struct Creds {
    token: Option<&'static str>,
    session: Option<&'static str>,
    csrf: Option<&'static str>,
}

fn request(method: &'static str, path: &str, creds: Creds, body: Option<&'static str>) -> api::Request {
    let mut req = honig::__private::new_request(method, path.to_owned(), vec![]).unwrap();
    let headers = req.headers_mut();
    if let Some(token) = creds.token {
        headers.append("authorization", HeaderValue::try_from(format!("Bearer {token}")).unwrap());
    }
    if let Some(csrf) = creds.csrf {
        headers.append("x-csrf-token", HeaderValue::from_static(csrf));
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
    honig::block_on(api::Server::new(shop()).into_service().handle(request(method, path, creds, body)))
}

fn json(resp: &api::Response) -> serde_json::Value {
    serde_json::from_slice(resp.body().bytes()).unwrap()
}

const CART: &str = r#"{"items": [{"sku": "ACA-0500", "quantity": 2}, {"sku": "CHE-0250", "quantity": 1}]}"#;

#[test]
fn a_visitor_browses_the_deals_and_an_account_gets_a_better_one() {
    let anonymous = send("GET", "/deals", Creds::default(), None);
    assert_eq!(json(&anonymous), serde_json::json!([{"name": "Chestnut honey", "price": "7.50", "percentOff": 10}]));
    let signed_in = send("GET", "/deals", Creds { session: Some("s-ann"), ..Creds::default() }, None);
    assert_eq!(json(&signed_in)[0]["percentOff"], 15);
    let forged = send("GET", "/deals", Creds { session: Some("forged"), ..Creds::default() }, None);
    assert_eq!(forged.status(), 401, "a refused session is not an anonymous visitor");
}

#[test]
fn checkout_needs_the_session_and_its_csrf_token() {
    let both = Creds { session: Some("s-ann"), csrf: Some("c-ann"), ..Creds::default() };
    let order = send("POST", "/checkout", both, Some(CART));
    assert_eq!(order.status(), 201);
    assert_eq!(json(&order), serde_json::json!({"id": 0, "status": "paid", "jars": 3, "total": "25.30"}));
    let cookie_only = Creds { session: Some("s-ann"), ..Creds::default() };
    assert_eq!(send("POST", "/checkout", cookie_only, Some(CART)).status(), 401, "both credentials are required");
    let other_session = Creds { session: Some("s-ann"), csrf: Some("c-bob"), ..Creds::default() };
    assert_eq!(send("POST", "/checkout", other_session, Some(CART)).status(), 403, "the token of another session");
}

#[test]
fn a_cancelled_order_keeps_its_id() {
    let service = api::Server::new(shop()).into_service();
    let both = Creds { session: Some("s-ann"), csrf: Some("c-ann"), ..Creds::default() };
    let checkout =
        || json(&honig::block_on(service.handle(request("POST", "/checkout", both, Some(CART)))))["id"].clone();
    assert_eq!((checkout(), checkout()), (0.into(), 1.into()));
    let write = Creds { token: Some("write"), ..Creds::default() };
    assert_eq!(honig::block_on(service.handle(request("DELETE", "/orders/0", write, None))).status(), 204);
    assert_eq!(checkout(), 2, "the ID of a cancelled order is not given again");
}

#[test]
fn a_cart_with_an_invalid_sku_never_reaches_the_handler() {
    let both = Creds { session: Some("s-ann"), csrf: Some("c-ann"), ..Creds::default() };
    let refused = send("POST", "/checkout", both, Some(r#"{"items": [{"sku": "acacia", "quantity": 1}]}"#));
    assert_eq!(refused.status(), 400);
    assert_eq!(json(&refused)["errors"][0]["pointer"], "#/items/0/sku");
    let unknown = send("POST", "/checkout", both, Some(r#"{"items": [{"sku": "LIN-0500", "quantity": 1}]}"#));
    assert_eq!(unknown.status(), 422, "a valid SKU of a honey that the shop does not sell");
}

#[test]
fn either_permission_lists_the_orders_and_only_one_cancels() {
    let service = api::Server::new(shop()).into_service();
    let send = |method, path, creds, body| honig::block_on(service.handle(request(method, path, creds, body)));
    let with = |token: &'static str| Creds { token: Some(token), ..Creds::default() };
    let both = Creds { session: Some("s-ann"), csrf: Some("c-ann"), ..Creds::default() };
    assert_eq!(send("POST", "/checkout", both, Some(CART)).status(), 201);
    assert_eq!(send("GET", "/orders", with("read"), None).status(), 200);
    assert_eq!(send("GET", "/orders", with("write"), None).status(), 200, "the second requirement counts too");
    assert_eq!(send("GET", "/orders", with("none"), None).status(), 403);
    let refused = send("DELETE", "/orders/0", with("read"), None);
    assert_eq!(refused.status(), 403);
    assert_eq!(
        refused.headers().get("www-authenticate").and_then(|v| v.to_str().ok()),
        Some("Bearer error=\"insufficient_scope\", scope=\"orders:write\""),
    );
    assert_eq!(send("DELETE", "/orders/0", with("write"), None).status(), 204);
}

#[tokio::test]
async fn an_account_signs_up_signs_in_buys_and_signs_out() {
    let service = api::Server::new(shop()).into_service();
    let anonymous = Creds::default();
    let ann = r#"{"email": "ann@example.com", "password": "a long passphrase"}"#;

    let created = service.handle(request("POST", "/accounts", Creds::default(), Some(ann))).await;
    assert_eq!(created.status(), 201);
    assert_eq!(json(&created), serde_json::json!({"id": 0, "email": "ann@example.com"}), "no password comes back");
    let again = service.handle(request("POST", "/accounts", Creds::default(), Some(ann))).await;
    assert_eq!(again.status(), 409);
    let short = r#"{"email": "bob@example.com", "password": "short"}"#;
    assert_eq!(service.handle(request("POST", "/accounts", Creds::default(), Some(short))).await.status(), 400);

    let wrong = r#"{"email": "ann@example.com", "password": "another passphrase"}"#;
    assert_eq!(service.handle(request("POST", "/session", anonymous, Some(wrong))).await.status(), 401);
    let nobody = r#"{"email": "bob@example.com", "password": "a long passphrase"}"#;
    assert_eq!(service.handle(request("POST", "/session", anonymous, Some(nobody))).await.status(), 401);

    let signed_in = service.handle(request("POST", "/session", anonymous, Some(ann))).await;
    assert_eq!(signed_in.status(), 204);
    let cookie = signed_in.headers().get("set-cookie").and_then(|v| v.to_str().ok()).unwrap().to_owned();
    assert!(cookie.ends_with("; Max-Age=86400; Path=/; HttpOnly; Secure; SameSite=Lax"), "{cookie}");
    let session = cookie.split(';').next().unwrap().to_owned();
    let csrf = signed_in.headers().get("x-csrf-token").cloned().unwrap();

    let with_session = |method: &'static str, path: &str, body: Option<&'static str>| {
        let mut req = request(method, path, anonymous, body);
        req.headers_mut().append("cookie", HeaderValue::try_from(session.clone()).unwrap());
        req.headers_mut().append("x-csrf-token", csrf.clone());
        service.handle(req)
    };
    assert_eq!(with_session("POST", "/checkout", Some(CART)).await.status(), 201);
    let signed_out = with_session("DELETE", "/session", None).await;
    assert_eq!(signed_out.status(), 204);
    assert!(signed_out.headers().get("set-cookie").is_some_and(|v| v.as_bytes().starts_with(b"session=; Max-Age=0")));
    assert_eq!(with_session("POST", "/checkout", Some(CART)).await.status(), 401, "the session has ended");
}

// ANCHOR: optional-rate-limit
/// Anonymous visitors of `/deals` get at most `limit` requests. A shopper whose session passed is never limited.
fn limit_anonymous(
    limit: u32,
) -> tower::filter::FilterLayer<impl Fn(api::Request) -> Result<api::Request, api::ApiError> + Clone> {
    let used = Arc::new(std::sync::atomic::AtomicU32::new(0));
    tower::filter::FilterLayer::new(move |req: api::Request| {
        let signed_in = req.extensions().get::<api::Passed<api::server::SchemeValue<Shop>>>().is_some();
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
    let service = api::Server::new(shop()).operation_layer(limit_anonymous(2)).into_service();
    let get = |session: Option<&'static str>| {
        let creds = Creds { session, ..Creds::default() };
        honig::block_on(service.handle(request("GET", "/deals", creds, None))).status().as_u16()
    };
    assert_eq!([get(None), get(None), get(None)], [200, 200, 429], "the third anonymous request is over the limit");
    assert_eq!([get(Some("s-ann")), get(Some("s-ann"))], [200, 200], "a signed-in sender is not counted");
}

#[test]
fn a_cookie_of_the_jar_meets_the_session_requirement() {
    let service = api::Server::new(shop()).into_service();
    let own = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&own);
    let transport = tower::service_fn(move |mut req: api::Request| {
        *seen.lock().unwrap() = req.headers().get("cookie").cloned();
        req.headers_mut().insert("cookie", HeaderValue::from_static("session=s-ann"));
        let answered = service.handle(req);
        async move { Ok::<_, std::convert::Infallible>(answered.await) }
    });
    // ANCHOR: cookie-from-transport
    let client = api::Client::new(transport).with_session_from_transport().with_csrf("c-ann");
    // ANCHOR_END: cookie-from-transport
    let cart: types::Cart = serde_json::from_str(CART).unwrap();
    let done = honig::block_on(client.checkout(ops::checkout::Params::new(cart))).unwrap();
    assert!(matches!(done, ops::checkout::Response::Created(order) if order.jars == 3));
    assert_eq!(*own.lock().unwrap(), None, "the client sends no cookie of its own");
}

#[test]
fn a_problem_carries_the_request_id_as_instance() {
    let service = api::Server::new(shop()).into_service();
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
    let service = api::Server::new(shop()).into_service();
    let both = Creds { session: Some("s-ann"), csrf: Some("c-ann"), ..Creds::default() };
    assert_eq!(honig::block_on(service.handle(request("POST", "/checkout", both, Some(CART)))).status(), 201);
    let with = Creds { token: Some("write"), ..Creds::default() };
    let mut req = request("PUT", "/orders/0/gift-note", with, None);
    *req.body_mut() = honig::Body::from(GIFT_NOTE.as_str().as_bytes().to_vec());
    req.headers_mut().append("content-type", HeaderValue::from_static("text/plain"));
    let stored = honig::block_on(service.handle(req));
    assert_eq!(stored.status(), 204);
}

/// The answer to a sign-in that carries `lines` as `Set-Cookie`, as a browser reads it when `browser`.
fn signed_in(lines: &'static [&'static str], browser: bool) -> Result<ops::sign_in::Response, api::ClientError> {
    let transport = tower::service_fn(move |_: api::Request| {
        let mut resp = honig::__private::new_response(204);
        resp.headers_mut().insert("x-csrf-token", HeaderValue::from_static("c-ann"));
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
    honig::block_on(api::Client::new(transport).sign_in(ops::sign_in::Params::new(credentials)))
}

/// A browser stores the session cookie and hides `Set-Cookie` from the page (the Fetch standard). So the client reads
/// the header as hidden, not as missing. Elsewhere every line arrives, one cookie each, though the header is a string.
#[test]
fn a_cookie_that_a_browser_hides_is_hidden_and_every_other_arrives() {
    let ops::sign_in::Response::NoContent { set_cookie, .. } = signed_in(&[], true).unwrap() else { panic!("no 204") };
    assert!(set_cookie.is_hidden());
    let two = signed_in(&["session=s; HttpOnly", "seen=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT"], false);
    let Ok(ops::sign_in::Response::NoContent { set_cookie, .. }) = two else { panic!("{two:?}") };
    assert_eq!(set_cookie.cookies().map(<[String]>::len), Some(2));
    let missing = signed_in(&[], false);
    assert!(
        matches!(&missing, Err(api::ClientError::Decode { message, .. }) if message.ends_with("is required")),
        "{missing:?}"
    );
}
