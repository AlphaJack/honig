//! The public API of the honey shop, with the snippets that the book quotes from it.

use honig::__private::HidesSetCookie;
use honig::__private::new_request;
use honig::__private::new_response;
use honig::Body;
use honig::http::HeaderValue;
use honig::http::StatusCode;
use honig::jiff::{SignedDuration, Timestamp};
use std::sync::{Arc, Mutex};

use shop::api::public::{
    self as api,
    operations::{self as ops, AccountScope},
    types,
};
use shop::problem;
use shop::{AccountId, Shop};

mod oauth;
mod orders;
#[path = "../support/wide_events.rs"]
mod wide_events;

const ANN: AccountId = AccountId(0);
const BOB: AccountId = AccountId(1);

/// Two sessions of the web shop, and one token of an app per set of permissions.
fn shop() -> Shop {
    Shop::default()
        .with_deal("Chestnut honey", "7.50".try_into().unwrap(), 10.try_into().unwrap(), 15.try_into().unwrap())
        .with_session("s-ann", "c-ann", ANN)
        .with_session("s-bob", "c-bob", BOB)
        .with_grant("read", ANN, &[AccountScope::OrdersRead])
        .with_grant("write", ANN, &[AccountScope::OrdersWrite])
        .with_grant("none", ANN, &[])
}

#[derive(Default, Clone, Copy)]
struct Creds {
    token: Option<&'static str>,
    session: Option<&'static str>,
    csrf: Option<&'static str>,
}

fn request(method: &'static str, path: &str, creds: Creds, body: Option<&'static str>) -> api::Request {
    let mut req = new_request(method, path.to_owned(), vec![]).unwrap();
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
        *req.body_mut() = Body::from(body.as_bytes().to_vec());
    }
    req
}

async fn send(method: &'static str, path: &str, creds: Creds, body: Option<&'static str>) -> api::Response {
    api::Server::new(shop()).into_service().handle(request(method, path, creds, body)).await
}

fn json(resp: &api::Response) -> serde_json::Value {
    serde_json::from_slice(resp.body().bytes()).unwrap()
}

const CART: &str = r#"{"items": [{"sku": "ACA-0500", "quantity": 2}, {"sku": "CHE-0250", "quantity": 1}]}"#;

#[tokio::test]
async fn a_visitor_browses_the_deals_and_an_account_gets_a_better_one() {
    let anonymous = send("GET", "/deals", Creds::default(), None).await;
    assert_eq!(json(&anonymous), serde_json::json!([{"name": "Chestnut honey", "price": "7.50", "percentOff": 10}]));
    let signed_in = send("GET", "/deals", Creds { session: Some("s-ann"), ..Creds::default() }, None).await;
    assert_eq!(json(&signed_in)[0]["percentOff"], 15);
    let forged = send("GET", "/deals", Creds { session: Some("forged"), ..Creds::default() }, None).await;
    assert_eq!(forged.status(), 401, "a refused session is not an anonymous visitor");
}

#[tokio::test]
async fn checkout_needs_the_session_and_its_csrf_token() {
    let both = Creds { session: Some("s-ann"), csrf: Some("c-ann"), ..Creds::default() };
    let order = send("POST", "/checkout", both, Some(CART)).await;
    assert_eq!(order.status(), 201);
    assert_eq!(json(&order), serde_json::json!({"id": 0, "status": "paid", "jars": 3, "total": "25.30"}));
    let cookie_only = Creds { session: Some("s-ann"), ..Creds::default() };
    assert_eq!(send("POST", "/checkout", cookie_only, Some(CART)).await.status(), 401, "both credentials are required");
    let other_session = Creds { session: Some("s-ann"), csrf: Some("c-bob"), ..Creds::default() };
    assert_eq!(
        send("POST", "/checkout", other_session, Some(CART)).await.status(),
        403,
        "the token of another session"
    );
}

/// The shop's own error and a rejection of the server go out in the one format that the description declares.
#[tokio::test]
async fn every_error_is_problem_details() {
    let other_session = Creds { session: Some("s-ann"), csrf: Some("c-bob"), ..Creds::default() };
    let by_shop = send("POST", "/checkout", other_session, Some(CART)).await;
    let by_server = send("GET", "/deals", Creds { session: Some("forged"), ..Creds::default() }, None).await;
    for answer in [by_shop, by_server] {
        let media = answer.headers().get("content-type").unwrap();
        assert_eq!(media, "application/problem+json", "{:?}", json(&answer));
        let body = json(&answer);
        assert_eq!(body["type"], "about:blank", "{body}");
        assert!(body["title"].is_string() && body["detail"].is_string(), "{body}");
    }
}

#[tokio::test]
async fn a_cancelled_order_keeps_its_id() {
    let service = api::Server::new(shop()).into_service();
    let both = Creds { session: Some("s-ann"), csrf: Some("c-ann"), ..Creds::default() };
    let checkout = async || json(&service.handle(request("POST", "/checkout", both, Some(CART))).await)["id"].clone();
    assert_eq!((checkout().await, checkout().await), (0.into(), 1.into()));
    let write = Creds { token: Some("write"), ..Creds::default() };
    assert_eq!(service.handle(request("DELETE", "/orders/0", write, None)).await.status(), 204);
    assert_eq!(checkout().await, 2, "the ID of a cancelled order is not given again");
}

#[tokio::test]
async fn a_cart_with_an_invalid_sku_never_reaches_the_handler() {
    let both = Creds { session: Some("s-ann"), csrf: Some("c-ann"), ..Creds::default() };
    let refused = send("POST", "/checkout", both, Some(r#"{"items": [{"sku": "acacia", "quantity": 1}]}"#)).await;
    assert_eq!(refused.status(), 400);
    assert_eq!(json(&refused)["errors"][0]["pointer"], "#/items/0/sku");
    let unknown = send("POST", "/checkout", both, Some(r#"{"items": [{"sku": "LIN-0500", "quantity": 1}]}"#)).await;
    assert_eq!(unknown.status(), 422, "a valid SKU of a honey that the shop does not sell");
}

/// The handler answers an unknown SKU in the error schema that `checkout` declares, so the client decodes it.
#[tokio::test]
async fn a_client_decodes_the_422_of_an_unknown_sku() {
    let service = api::Server::new(shop()).into_service();
    let transport = tower::service_fn(move |mut req: api::Request| {
        req.headers_mut().insert("cookie", HeaderValue::from_static("session=s-ann"));
        let answered = service.handle(req);
        async move { Ok::<_, std::convert::Infallible>(answered.await) }
    });
    let client = api::Client::new("", transport).unwrap().with_session_from_transport().with_csrf("c-ann");
    let cart: types::Cart = serde_json::from_str(r#"{"items": [{"sku": "LIN-0500", "quantity": 1}]}"#).unwrap();
    let answer = client.checkout(ops::checkout::Params::new(cart)).await.unwrap();
    let refused = problem(StatusCode::UNPROCESSABLE_ENTITY, "the shop sells no such jar");
    assert_eq!(answer, ops::checkout::Response::UnprocessableEntity(refused));
}

#[tokio::test]
async fn either_permission_lists_the_orders_and_only_one_cancels() {
    let service = api::Server::new(shop()).into_service();
    let send = async |method, path, creds, body| service.handle(request(method, path, creds, body)).await;
    let with = |token: &'static str| Creds { token: Some(token), ..Creds::default() };
    let both = Creds { session: Some("s-ann"), csrf: Some("c-ann"), ..Creds::default() };
    assert_eq!(send("POST", "/checkout", both, Some(CART)).await.status(), 201);
    assert_eq!(send("GET", "/orders", with("read"), None).await.status(), 200);
    assert_eq!(send("GET", "/orders", with("write"), None).await.status(), 200, "the second requirement counts too");
    assert_eq!(send("GET", "/orders", with("none"), None).await.status(), 403);
    let refused = send("DELETE", "/orders/0", with("read"), None).await;
    assert_eq!(refused.status(), 403);
    assert_eq!(
        refused.headers().get("www-authenticate").and_then(|v| v.to_str().ok()),
        Some("Bearer error=\"insufficient_scope\", scope=\"orders:write\""),
    );
    assert_eq!(send("DELETE", "/orders/0", with("write"), None).await.status(), 204);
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

/// A session and an app's token of one account see the same orders: both refer to the account by the ID that
/// `create_account` returned.
#[tokio::test]
async fn a_token_sees_the_orders_of_its_accounts_session() {
    let service = api::Server::new(shop()).into_service();
    let ann = r#"{"email": "ann@example.com", "password": "a long passphrase"}"#;
    let created = service.handle(request("POST", "/accounts", Creds::default(), Some(ann))).await;
    assert_eq!(json(&created)["id"], 0, "the token `read` belongs to the account 0");
    let signed_in = service.handle(request("POST", "/session", Creds::default(), Some(ann))).await;
    let cookie = signed_in.headers().get("set-cookie").and_then(|v| v.to_str().ok()).unwrap();
    let session = HeaderValue::try_from(cookie.split(';').next().unwrap()).unwrap();
    let mut checkout = request("POST", "/checkout", Creds::default(), Some(CART));
    checkout.headers_mut().append("cookie", session);
    checkout.headers_mut().append("x-csrf-token", signed_in.headers()["x-csrf-token"].clone());
    assert_eq!(service.handle(checkout).await.status(), 201);
    let app = Creds { token: Some("read"), ..Creds::default() };
    let orders = service.handle(request("GET", "/orders", app, None)).await;
    assert_eq!(json(&orders).as_array().map(Vec::len), Some(1), "{:?}", json(&orders));
}

/// Two sign-ups with one email at once create one account: the second sees the first after its password is hashed.
#[tokio::test]
async fn two_sign_ups_with_one_email_at_once_create_one_account() {
    let service = api::Server::new(shop()).into_service();
    let ann = r#"{"email": "ann@example.com", "password": "a long passphrase"}"#;
    let (first, second) = tokio::join!(
        service.handle(request("POST", "/accounts", Creds::default(), Some(ann))),
        service.handle(request("POST", "/accounts", Creds::default(), Some(ann))),
    );
    let mut statuses = [first.status().as_u16(), second.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [201, 409]);
}

/// A session past its end answers 401 like one that never existed.
#[tokio::test]
async fn a_session_past_its_end_is_refused() {
    let yesterday = Timestamp::now() - SignedDuration::from_hours(24);
    let service = api::Server::new(shop().with_session_until("s-old", "c-old", ANN, yesterday)).into_service();
    let old = Creds { session: Some("s-old"), csrf: Some("c-old"), ..Creds::default() };
    assert_eq!(service.handle(request("DELETE", "/session", old, None)).await.status(), 401);
}

/// A stored hash that does not parse is a fault of the shop: 500, not a wrong password.
#[tokio::test]
async fn a_corrupt_password_hash_answers_500() {
    let shop = shop().with_account("ann@example.com".try_into().unwrap(), "not a hash".to_owned());
    let service = api::Server::new(shop).into_service();
    let ann = r#"{"email": "ann@example.com", "password": "a long passphrase"}"#;
    assert_eq!(service.handle(request("POST", "/session", Creds::default(), Some(ann))).await.status(), 500);
}

/// Signing in again ends the session of the cookie that the browser sent, so an old cookie stops working.
#[tokio::test]
async fn signing_in_again_ends_the_session_of_the_old_cookie() {
    let service = api::Server::new(shop()).into_service();
    let ann = r#"{"email": "ann@example.com", "password": "a long passphrase"}"#;
    assert_eq!(service.handle(request("POST", "/accounts", Creds::default(), Some(ann))).await.status(), 201);
    let old = Creds { session: Some("s-ann"), ..Creds::default() };
    assert_eq!(service.handle(request("POST", "/session", old, Some(ann))).await.status(), 204);
    let both = Creds { session: Some("s-ann"), csrf: Some("c-ann"), ..Creds::default() };
    assert_eq!(service.handle(request("DELETE", "/session", both, None)).await.status(), 401);
}

#[tokio::test]
async fn a_cookie_of_the_jar_meets_the_session_requirement() {
    let service = api::Server::new(shop()).into_service();
    let own = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&own);
    let transport = tower::service_fn(move |mut req: api::Request| {
        *seen.lock().unwrap() = req.headers().get("cookie").cloned();
        req.headers_mut().insert("cookie", HeaderValue::from_static("session=s-ann"));
        let answered = service.handle(req);
        async move { Ok::<_, std::convert::Infallible>(answered.await) }
    });
    let client = api::Client::new("", transport).unwrap().with_session_from_transport().with_csrf("c-ann");
    let cart: types::Cart = serde_json::from_str(CART).unwrap();
    let done = client.checkout(ops::checkout::Params::new(cart)).await.unwrap();
    assert!(matches!(done, ops::checkout::Response::Created(order) if order.jars == 3));
    assert_eq!(*own.lock().unwrap(), None, "the client sends no cookie of its own");
}

const GIFT_NOTE: types::SetGiftNoteBody =
    types::SetGiftNoteBody::from_static("Enjoy your honey!").expect("a short gift note");

#[tokio::test]
async fn a_constant_is_checked_when_the_crate_builds() {
    assert_eq!(GIFT_NOTE, "Enjoy your honey!");
    assert!(types::SetGiftNoteBody::from_static("A note that is far longer than forty characters").is_none());
    let service = api::Server::new(shop()).into_service();
    let both = Creds { session: Some("s-ann"), csrf: Some("c-ann"), ..Creds::default() };
    assert_eq!(service.handle(request("POST", "/checkout", both, Some(CART))).await.status(), 201);
    let with = Creds { token: Some("write"), ..Creds::default() };
    let mut req = request("PUT", "/orders/0/gift-note", with, None);
    *req.body_mut() = Body::from(GIFT_NOTE.as_str().as_bytes().to_vec());
    req.headers_mut().append("content-type", HeaderValue::from_static("text/plain"));
    let stored = service.handle(req).await;
    assert_eq!(stored.status(), 204);
}

/// The answer to a sign-in that carries `lines` as `Set-Cookie`, as a browser reads it when `browser`.
async fn signed_in(lines: &'static [&'static str], browser: bool) -> Result<ops::sign_in::Response, api::ClientError> {
    let transport = tower::service_fn(move |_: api::Request| {
        let mut resp = new_response(StatusCode::NO_CONTENT);
        resp.headers_mut().insert("x-csrf-token", HeaderValue::from_static("c-ann"));
        for line in lines {
            resp.headers_mut().append("set-cookie", HeaderValue::from_static(line));
        }
        if browser {
            resp.extensions_mut().insert(HidesSetCookie);
        }
        std::future::ready(Ok::<_, std::convert::Infallible>(resp))
    });
    let credentials = types::Credentials {
        email: "ann@example.com".try_into().unwrap(),
        password: "a long passphrase".to_owned().try_into().unwrap(),
    };
    api::Client::new("", transport).unwrap().sign_in(ops::sign_in::Params::new(credentials)).await
}

/// A browser stores the session cookie and hides `Set-Cookie` from the page (the Fetch standard). So the client reads
/// the header as hidden, not as missing. Elsewhere every line arrives, one cookie each, though the header is a string.
#[tokio::test]
async fn a_cookie_that_a_browser_hides_is_hidden_and_every_other_arrives() {
    let ops::sign_in::Response::NoContent { set_cookie, .. } = signed_in(&[], true).await.unwrap() else {
        panic!("no 204")
    };
    assert!(set_cookie.is_hidden());
    let two = signed_in(&["session=s; HttpOnly", "seen=1; Expires=Wed, 21 Oct 2026 07:28:00 GMT"], false).await;
    let Ok(ops::sign_in::Response::NoContent { set_cookie, .. }) = two else { panic!("{two:?}") };
    assert_eq!(set_cookie.cookies().map(<[String]>::len), Some(2));
    let missing = signed_in(&[], false).await;
    assert!(
        matches!(&missing, Err(api::ClientError::Decode { message, .. }) if message.ends_with("is required")),
        "{missing:?}"
    );
}

/// The `instance` of a refusal of honig is the trace ID of its request. A layer's own body goes out as it is.
#[tokio::test]
async fn a_refusal_names_the_trace_of_its_request() {
    let trace = "4bf92f3577b34da6a3ce929d0e0e4736";
    let traced = |mut req: api::Request| {
        let parent = HeaderValue::try_from(format!("00-{trace}-00f067aa0ba902b7-01")).unwrap();
        req.headers_mut().insert("traceparent", parent);
        req
    };
    let refuse = tower::filter::FilterLayer::new(|_: api::OperationRequest<_>| {
        Err::<api::OperationRequest<_>, _>(api::ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            &problem(StatusCode::TOO_MANY_REQUESTS, "slow down"),
        ))
    });
    let ((by_honig, by_layer), _) = wide_events::recorded(async {
        let by_honig = api::Server::new(shop())
            .into_service()
            .handle(traced(request("GET", "/orders", Creds::default(), None)))
            .await;
        let by_layer = api::Server::new(shop())
            .operation_layer(refuse)
            .into_service()
            .handle(traced(request("GET", "/deals", Creds::default(), None)))
            .await;
        (by_honig, by_layer)
    })
    .await;
    assert_eq!(by_honig.status(), 401);
    assert_eq!(by_layer.status(), 429);
    assert_eq!(json(&by_honig)["instance"], format!("urn:trace:{trace}"));
    assert_eq!(
        json(&by_layer),
        serde_json::json!({"type": "about:blank", "title": "Too Many Requests", "status": 429, "detail": "slow down"})
    );
}

/// A refusal that the operation declares is its `Response` variant, not a handler error: the span records no
/// `error.type`.
#[tokio::test]
async fn a_declared_refusal_is_no_handler_error() {
    let both = Creds { session: Some("s-ann"), csrf: Some("c-ann"), ..Creds::default() };
    let unknown_jar = request("POST", "/checkout", both, Some(r#"{"items": [{"sku": "LIN-0500", "quantity": 1}]}"#));
    let implicit = "/oauth/authorize?response_type=token&client_id=a&redirect_uri=b";
    let implicit = request("GET", implicit, Creds::default(), None);
    let mut unknown_scope = request("POST", "/oauth/device", Creds::default(), None);
    unknown_scope.headers_mut().insert("content-type", HeaderValue::from_static("application/x-www-form-urlencoded"));
    *unknown_scope.body_mut() = Body::from(&b"client_id=a&scope=nothing"[..]);
    let mut forged_cursor = new_request("GET", "/products?cursor=abc".to_owned(), vec![]).unwrap();
    let staff = HeaderValue::try_from(format!("Bearer {}", shop::TOKEN)).unwrap();
    forged_cursor.headers_mut().insert("authorization", staff);
    let (statuses, records) = wide_events::recorded(async {
        let public = api::Server::new(shop()).into_service();
        let internal = shop::api::internal::Server::new(shop()).into_service();
        let mut statuses = Vec::new();
        for req in [unknown_jar, implicit, unknown_scope] {
            statuses.push(public.handle(req).await.status().as_u16());
        }
        statuses.push(internal.handle(forged_cursor).await.status().as_u16());
        statuses
    })
    .await;
    assert_eq!(statuses, [422, 400, 400, 400]);
    assert_eq!(records.len(), 4);
    for record in records {
        assert_eq!(record.get("error.type"), None, "{record}");
    }
}

/// The `Debug` of a server and of its service shows the settings and not your `Api`.
#[test]
fn a_server_debugs_as_its_settings() {
    let server = api::Server::new(shop());
    let settings = "config: Config { max_body_bytes: 16777216, .. }, ..";
    assert_eq!(format!("{server:?}"), format!("Server {{ {settings} }}"));
    assert_eq!(format!("{:?}", server.into_service()), format!("ApiService {{ {settings} }}"));
}

/// A refusal of the shop decodes as the `Error` of the description, not as a status that the client does not know.
#[tokio::test]
async fn a_refusal_of_the_shop_decodes_as_its_error() {
    let service = api::Server::new(shop()).into_service();
    let client = api::Client::new("", service).unwrap().with_session("s-ann").with_csrf("c-bob");
    let note = ops::set_gift_note::Params::new(0, "For Bob".to_owned().try_into().unwrap());
    let refused = client.set_gift_note(note).await.unwrap().into_result().unwrap_err();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let consent = ops::authorize::Params {
        response_type: "token".to_owned(),
        client_id: "web-shop".to_owned(),
        redirect_uri: "https://shop.example.com/signed-in".to_owned(),
        scope: None,
        state: None,
        code_challenge: None,
        code_challenge_method: None,
    };
    let refused = client.authorize(consent).await.unwrap().into_result().unwrap_err();
    let ops::authorize::ErrorResponse::Default { status, body } = refused;
    assert_eq!((status.as_u16(), body.detail.as_str()), (400, "the response type is code"));
}
