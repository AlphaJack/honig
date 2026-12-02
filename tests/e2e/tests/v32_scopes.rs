//! Roles on a bearer token (3.1+ Security Requirement role names) in the way that a
//! fine-grained personal access token carries permissions. Requirements are
//! OR. A token that grants either permission passes. `verify_bearer` returns the
//! permissions of a token as the typed `BearerScope`, and the server checks them.

use honig::http::StatusCode;
use std::future::Future;

use e2e::v32_scopes::api::{self, operations as ops, server::BearerScope};

fn ok<T: Send>(r: T) -> impl Future<Output = Result<T, api::ApiError>> + Send {
    std::future::ready(Ok(r))
}

/// Each token is called after what it may do.
struct Server;

fn scopes_of(token: &str) -> Option<Vec<BearerScope>> {
    match token {
        "read" => Some(vec![BearerScope::OrdersRead]),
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
        Ok(scopes_of(token).map(|scopes| api::Granted { value: "ann".to_owned(), scopes }))
    }

    fn list_orders(
        &self,
        _: ops::list_orders::Params,
        _: ops::list_orders::Security<Self>,
        _: &api::Context<'_>,
    ) -> impl Future<Output = ops::list_orders::Result> + Send {
        ok(ops::list_orders::Response::NoContent)
    }
    fn create_order(
        &self,
        _: ops::create_order::Params,
        _: ops::create_order::Security<Self>,
        _: &api::Context<'_>,
    ) -> impl Future<Output = ops::create_order::Result> + Send {
        ok(ops::create_order::Response::NoContent)
    }
    fn list_refunds(
        &self,
        _: ops::list_refunds::Params,
        _: ops::list_refunds::Security<Self>,
        _: &api::Context<'_>,
    ) -> impl Future<Output = ops::list_refunds::Result> + Send {
        ok(ops::list_refunds::Response::NoContent)
    }
    fn create_refund(
        &self,
        _: ops::create_refund::Params,
        _: ops::create_refund::Security<Self>,
        _: &api::Context<'_>,
    ) -> impl Future<Output = ops::create_refund::Result> + Send {
        ok(ops::create_refund::Response::NoContent)
    }
    fn open(&self, _: ops::open::Params, _: &api::Context<'_>) -> impl Future<Output = ops::open::Result> + Send {
        ok(ops::open::Response::NoContent)
    }
}

fn answer(api: impl api::Api, method: &'static str, path: &str, token: Option<&str>) -> api::Response {
    let mut req = honig::__private::new_request(method, path.to_owned(), vec![]).unwrap();
    if let Some(t) = token {
        req.headers_mut().append("authorization", honig::http::HeaderValue::try_from(format!("Bearer {t}")).unwrap());
    }
    honig::block_on(api::Server::new(api).into_service().handle(req))
}

fn send(method: &'static str, path: &str, token: Option<&str>) -> u16 {
    answer(Server, method, path, token).status().as_u16()
}

#[test]
fn either_permission_passes_an_or_requirement() {
    assert_eq!(send("GET", "/orders", Some("read")), 204);
    assert_eq!(send("GET", "/orders", Some("write")), 204, "the second requirement counts too");
    assert_eq!(send("GET", "/orders", Some("admin")), 403);
}

#[test]
fn a_single_requirement_needs_its_permission() {
    assert_eq!(send("POST", "/orders", Some("write")), 204);
    assert_eq!(send("POST", "/orders", Some("read")), 403);
}

#[test]
fn a_missing_permission_is_403_with_insufficient_scope() {
    let resp = answer(Server, "POST", "/orders", Some("read"));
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
#[test]
fn dotted_scopes_that_share_a_prefix_stay_apart() {
    assert_eq!(send("GET", "/refunds", Some("refunds.read-all")), 204);
    assert_eq!(send("POST", "/refunds", Some("refunds.read-all")), 403);
}

#[test]
fn a_token_that_the_api_refuses_is_401_not_403() {
    assert_eq!(send("POST", "/orders", Some("expired")), 401);
}

#[test]
fn a_missing_token_is_401_before_any_layer() {
    assert_eq!(send("GET", "/orders", None), 401);
}

#[test]
fn an_operation_without_security_needs_no_scope() {
    assert_eq!(send("GET", "/public", None), 204);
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

/// Says who sent the request: the text of the token, or nobody for `Bearer anon`.
struct Named;

impl api::Api for Named {
    type Bearer = String;

    async fn verify_bearer(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<String, BearerScope>>, api::ApiError> {
        let scopes = vec![BearerScope::OrdersRead, BearerScope::OrdersWrite];
        Ok((token != "anon").then(|| api::Granted { value: token.to_owned(), scopes }))
    }

    fn list_orders(
        &self,
        _: ops::list_orders::Params,
        owner: ops::list_orders::Security<Self>,
        _: &api::Context<'_>,
    ) -> impl Future<Output = ops::list_orders::Result> + Send {
        // A secured operation with one scheme gets the value of that scheme itself, not an `Option` or an enum.
        assert!(!owner.is_empty());
        ok(ops::list_orders::Response::NoContent)
    }
    fn create_order(
        &self,
        _: ops::create_order::Params,
        _: ops::create_order::Security<Self>,
        _: &api::Context<'_>,
    ) -> impl Future<Output = ops::create_order::Result> + Send {
        ok(ops::create_order::Response::NoContent)
    }
    fn list_refunds(
        &self,
        _: ops::list_refunds::Params,
        _: ops::list_refunds::Security<Self>,
        _: &api::Context<'_>,
    ) -> impl Future<Output = ops::list_refunds::Result> + Send {
        ok(ops::list_refunds::Response::NoContent)
    }
    fn create_refund(
        &self,
        _: ops::create_refund::Params,
        _: ops::create_refund::Security<Self>,
        _: &api::Context<'_>,
    ) -> impl Future<Output = ops::create_refund::Result> + Send {
        ok(ops::create_refund::Response::NoContent)
    }
    fn open(&self, _: ops::open::Params, _: &api::Context<'_>) -> impl Future<Output = ops::open::Result> + Send {
        // An operation without `security` sees no sender.
        ok(ops::open::Response::NoContent)
    }
}

#[test]
fn each_operation_takes_the_caller_its_security_asks_for() {
    assert_eq!(answer(Named, "GET", "/orders", Some("ann")).status(), 204, "the sender reaches a secured operation");
    assert_eq!(answer(Named, "GET", "/orders", Some("anon")).status(), 401, "nobody does not");
    assert_eq!(answer(Named, "GET", "/public", None).status(), 204, "a public operation needs nobody");
}

/// A server whose handler refuses every token it sees: it was revoked after `verify_bearer` checked it.
struct Revoked;

impl api::Api for Revoked {
    type Bearer = ();
    async fn verify_bearer(
        &self,
        _: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<(), BearerScope>>, api::ApiError> {
        Ok(Some(api::Granted { value: (), scopes: vec![BearerScope::OrdersRead, BearerScope::OrdersWrite] }))
    }

    fn list_orders(
        &self,
        _: ops::list_orders::Params,
        _: ops::list_orders::Security<Self>,
        _: &api::Context<'_>,
    ) -> impl Future<Output = ops::list_orders::Result> + Send {
        std::future::ready(Err(api::ApiError::from(honig::Problem::new(
            StatusCode::UNAUTHORIZED,
            "the token was revoked",
        ))))
    }
    fn create_order(
        &self,
        _: ops::create_order::Params,
        _: ops::create_order::Security<Self>,
        _: &api::Context<'_>,
    ) -> impl Future<Output = ops::create_order::Result> + Send {
        ok(ops::create_order::Response::NoContent)
    }
    fn list_refunds(
        &self,
        _: ops::list_refunds::Params,
        _: ops::list_refunds::Security<Self>,
        _: &api::Context<'_>,
    ) -> impl Future<Output = ops::list_refunds::Result> + Send {
        ok(ops::list_refunds::Response::NoContent)
    }
    fn create_refund(
        &self,
        _: ops::create_refund::Params,
        _: ops::create_refund::Security<Self>,
        _: &api::Context<'_>,
    ) -> impl Future<Output = ops::create_refund::Result> + Send {
        ok(ops::create_refund::Response::NoContent)
    }
    fn open(&self, _: ops::open::Params, _: &api::Context<'_>) -> impl Future<Output = ops::open::Result> + Send {
        ok(ops::open::Response::NoContent)
    }
}

/// RFC 9110 section 15.5.2: a 401 carries a challenge for the operation's schemes. That applies to the one the server
/// sends without a token and for the one a handler returns for a token it refuses.
#[test]
fn every_401_carries_a_challenge() {
    let challenge = |token: Option<&str>| {
        let resp = answer(Revoked, "GET", "/orders", token);
        (
            resp.status().as_u16(),
            resp.headers().get("www-authenticate").and_then(|v| v.to_str().ok()).map(str::to_owned),
        )
    };
    assert_eq!(challenge(None), (401, Some("Bearer".to_owned())), "no token");
    assert_eq!(challenge(Some("read")), (401, Some("Bearer".to_owned())), "a token the handler refuses");
}
