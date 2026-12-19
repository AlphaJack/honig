//! Roles on a bearer token (3.1+ Security Requirement role names) in the way that a
//! fine-grained personal access token carries permissions. Requirements are
//! OR. A token that grants either permission passes. `verify_bearer` returns the
//! permissions of a token as the typed `BearerScope`, and the server checks them.

use e2e::v32_scopes::api::Problem;
use honig::__private::new_request;
use honig::http::HeaderValue;
use honig::http::StatusCode;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use e2e::v32_scopes::api::{
    self,
    operations::{self as ops, BearerScope},
};

/// Each token is called after what it may do, and is the value of the scheme. A handler refuses `revoked`.
struct Server;

fn scopes_of(token: &str) -> Option<Vec<BearerScope>> {
    match token {
        "read" | "revoked" => Some(vec![BearerScope::OrdersRead]),
        "write" => Some(vec![BearerScope::OrdersWrite]),
        "read+write" => Some(vec![BearerScope::OrdersRead, BearerScope::OrdersWrite]),
        "admin" => Some(vec![]),
        "refunds.read-all" => Some(vec![BearerScope::RefundsReadAll]),
        _ => None,
    }
}

impl api::Api for Server {
    type Bearer = String;
    async fn verify_bearer(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<String, BearerScope>>, api::ApiError> {
        Ok(scopes_of(token).map(|scopes| api::Granted::new(token.to_owned(), scopes)))
    }

    async fn list_orders(
        &self,
        req: ops::list_orders::Request<Self>,
    ) -> Result<ops::list_orders::Response, api::ApiError> {
        // A secured operation with one scheme gets the value of that scheme itself, not an `Option` or an enum.
        unrevoked(&req.security)?;
        Ok(ops::list_orders::Response::Ok(req.params.lang.unwrap_or_default()))
    }
    async fn create_order(
        &self,
        req: ops::create_order::Request<Self>,
    ) -> Result<ops::create_order::Response, api::ApiError> {
        unrevoked(&req.security)?;
        Ok(ops::create_order::Response::Ok(req.params.lang.unwrap_or_default()))
    }
    async fn list_refunds(
        &self,
        req: ops::list_refunds::Request<Self>,
    ) -> Result<ops::list_refunds::Response, api::ApiError> {
        unrevoked(&req.security)?;
        Ok(ops::list_refunds::Response::Ok(req.params.lang.unwrap_or_default()))
    }
    async fn create_refund(
        &self,
        req: ops::create_refund::Request<Self>,
    ) -> Result<ops::create_refund::Response, api::ApiError> {
        unrevoked(&req.security)?;
        Ok(ops::create_refund::Response::Ok(req.params.lang.unwrap_or_default()))
    }
    async fn open(&self, req: ops::open::Request) -> Result<ops::open::Response, api::ApiError> {
        // An operation without `security` sees no sender.
        Ok(ops::open::Response::Ok(req.params.lang.unwrap_or_default()))
    }
}

/// Refuses the token `revoked`, which the identity provider still grants.
fn unrevoked(token: &str) -> Result<(), api::ApiError> {
    if token == "revoked" {
        return Err(api::ApiError::from(Problem::new(StatusCode::UNAUTHORIZED, "the token was revoked")));
    }
    Ok(())
}

async fn answer(method: &'static str, path: &str, token: Option<&str>) -> api::Response {
    let mut req = new_request(method, path.to_owned(), vec![]).unwrap();
    if let Some(t) = token {
        req.headers_mut().append("authorization", HeaderValue::try_from(format!("Bearer {t}")).unwrap());
    }
    api::Server::new(Server).into_service().handle(req).await
}

async fn send(method: &'static str, path: &str, token: Option<&str>) -> u16 {
    answer(method, path, token).await.status().as_u16()
}

#[tokio::test]
async fn either_permission_passes_an_or_requirement() {
    assert_eq!(send("GET", "/orders", Some("read")).await, 200);
    assert_eq!(send("GET", "/orders", Some("write")).await, 200, "the second requirement counts too");
    assert_eq!(send("GET", "/orders", Some("admin")).await, 403);
}

#[tokio::test]
async fn a_single_requirement_needs_its_permission() {
    assert_eq!(send("POST", "/orders", Some("write")).await, 200);
    assert_eq!(send("POST", "/orders", Some("read")).await, 403);
}

#[tokio::test]
async fn a_missing_permission_is_403_with_insufficient_scope() {
    let resp = answer("POST", "/orders", Some("read")).await;
    assert_eq!(resp.status().as_u16(), 403);
    assert_eq!(
        resp.headers().get("www-authenticate").and_then(|v| v.to_str().ok()),
        Some("Bearer error=\"insufficient_scope\", scope=\"orders:write\""),
        "the challenge names the scope that the token needs"
    );
    let body = String::from_utf8_lossy(resp.body().bytes()).into_owned();
    assert!(body.contains("`orders:write`"), "the message names the missing scope: {body}");
}

/// `refunds`, `refunds.read` and `refunds.read-all` are three scopes: a prefix grants nothing more.
#[tokio::test]
async fn dotted_scopes_that_share_a_prefix_stay_apart() {
    assert_eq!(send("GET", "/refunds", Some("refunds.read-all")).await, 200);
    assert_eq!(send("POST", "/refunds", Some("refunds.read-all")).await, 403);
}

#[tokio::test]
async fn a_token_that_the_api_refuses_is_401_not_403() {
    assert_eq!(send("POST", "/orders", Some("expired")).await, 401);
}

#[tokio::test]
async fn a_missing_token_is_401_before_any_layer() {
    let reached = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&reached);
    let server = api::Server::new(Server).operation_layer(tower::util::MapRequestLayer::new(
        move |req: api::OperationRequest<Server>| {
            counted.fetch_add(1, Ordering::Relaxed);
            req
        },
    ));
    let service = server.into_service();
    let resp = service.handle(new_request("GET", "/orders".to_owned(), vec![]).unwrap()).await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(reached.load(Ordering::Relaxed), 0);
    let mut signed = new_request("GET", "/orders".to_owned(), vec![]).unwrap();
    signed.headers_mut().append("authorization", HeaderValue::from_static("Bearer read"));
    assert_eq!(service.handle(signed).await.status(), StatusCode::OK);
    assert_eq!(reached.load(Ordering::Relaxed), 1, "a request with its token reaches the layer");
}

#[tokio::test]
async fn an_operation_without_security_needs_no_scope() {
    assert_eq!(send("GET", "/public", None).await, 200);
    let answer = answer("GET", "/public?lang=de", None).await;
    assert_eq!(answer.body().bytes(), b"\"de\"", "the language that the request asks for");
}

#[test]
fn scopes_roundtrip_their_names() {
    let all = [
        BearerScope::OrdersRead,
        BearerScope::OrdersWrite,
        BearerScope::Refunds,
        BearerScope::RefundsRead,
        BearerScope::RefundsReadAll,
    ];
    for s in all {
        assert_eq!(BearerScope::from_name(s.as_str()), Some(s));
    }
    assert_eq!(BearerScope::from_name("orders:admin"), None);
}

#[tokio::test]
async fn each_operation_takes_the_caller_its_security_asks_for() {
    assert_eq!(send("GET", "/orders", Some("read")).await, 200, "the sender reaches a secured operation");
    assert_eq!(send("GET", "/orders", Some("anon")).await, 401, "nobody does not");
    assert_eq!(send("GET", "/public", None).await, 200, "a public operation needs nobody");
}

/// RFC 9110 section 15.5.2: a 401 carries a challenge for the operation's schemes. That applies to the one the server
/// sends without a token and for the one a handler returns for a token it refuses.
#[tokio::test]
async fn every_401_carries_a_challenge() {
    let challenge = async |token: Option<&str>| {
        let resp = answer("GET", "/orders", token).await;
        (
            resp.status().as_u16(),
            resp.headers().get("www-authenticate").and_then(|v| v.to_str().ok()).map(str::to_owned),
        )
    };
    assert_eq!(challenge(None).await, (401, Some("Bearer".to_owned())), "no token");
    assert_eq!(challenge(Some("revoked")).await, (401, Some("Bearer".to_owned())), "a token the handler refuses");
}
