//! Roles on a bearer token (3.1+ Security Requirement role names) in the way that a
//! fine-grained personal access token carries permissions. Requirements are
//! OR. A token that grants either permission passes. `verify_pat` returns the
//! permissions of a token as the typed `PatScope`, and the server checks them.

use std::future::Future;

use std::collections::BTreeMap;

use e2e::v32_scopes::api::{self, operations as ops, server::PatScope};

fn ok<T: Send>(r: T) -> impl Future<Output = Result<T, api::ApiError>> + Send {
    std::future::ready(Ok(r))
}

// ANCHOR: tokens
/// The orders of a shop. It stores the owner of each token and what the token may do.
struct Server {
    tokens: BTreeMap<String, Token>,
}

struct Token {
    owner: String,
    scopes: Vec<PatScope>,
}
// ANCHOR_END: tokens

impl Server {
    /// A server with one token per set of permissions, each called after what it may do.
    fn new() -> Self {
        let token = |scopes: &[PatScope]| Token { owner: "ann".to_owned(), scopes: scopes.to_vec() };
        let tokens = [
            ("read", token(&[PatScope::OrdersRead])),
            ("write", token(&[PatScope::OrdersWrite])),
            ("read+write", token(&[PatScope::OrdersRead, PatScope::OrdersWrite])),
            ("admin", token(&[])),
        ];
        Self { tokens: tokens.into_iter().map(|(text, token)| (text.to_owned(), token)).collect() }
    }
}

impl api::Api for Server {
    type Pat = String;
    // ANCHOR: scopes
    /// The owner of the token and the permissions that it grants. `None` for a token that the shop does not know.
    async fn verify_pat(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<honig::Granted<String, PatScope>>, api::ApiError> {
        let found = self.tokens.get(token);
        Ok(found.map(|token| honig::Granted { value: token.owner.clone(), scopes: token.scopes.clone() }))
    }
    // ANCHOR_END: scopes

    fn list_orders(
        &self,
        _: ops::list_orders::Params,
        _: &api::Context<'_, ops::list_orders::Security<Self>>,
    ) -> impl Future<Output = Result<ops::list_orders::Response, api::ApiError>> + Send {
        ok(ops::list_orders::Response::NoContent)
    }
    fn create_order(
        &self,
        _: ops::create_order::Params,
        _: &api::Context<'_, ops::create_order::Security<Self>>,
    ) -> impl Future<Output = Result<ops::create_order::Response, api::ApiError>> + Send {
        ok(ops::create_order::Response::NoContent)
    }
    fn open(
        &self,
        _: ops::open::Params,
        _: &api::Context<'_>,
    ) -> impl Future<Output = Result<ops::open::Response, api::ApiError>> + Send {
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
    answer(Server::new(), method, path, token).status().as_u16()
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
    let resp = answer(Server::new(), "POST", "/orders", Some("read"));
    assert_eq!(resp.status().as_u16(), 403);
    assert_eq!(
        resp.headers().get("www-authenticate").and_then(|v| v.to_str().ok()),
        Some("Bearer error=\"insufficient_scope\", scope=\"orders:write\""),
        "the challenge names the scope that the token needs"
    );
    let body = String::from_utf8_lossy(resp.body().bytes()).into_owned();
    assert!(body.contains("`orders:write`"), "the message names the missing scope: {body}");
}

#[test]
fn a_token_that_the_api_refuses_is_401_not_403() {
    assert_eq!(send("POST", "/orders", Some("bad")), 401);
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
    for s in [PatScope::OrdersRead, PatScope::OrdersWrite] {
        assert_eq!(PatScope::from_name(s.as_str()), Some(s));
    }
    assert_eq!(PatScope::from_name("orders:admin"), None);
}

/// Says who sent the request: the text of the token, or nobody for `Bearer anon`.
struct Named;

impl api::Api for Named {
    type Pat = String;

    async fn verify_pat(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<honig::Granted<String, PatScope>>, api::ApiError> {
        let scopes = vec![PatScope::OrdersRead, PatScope::OrdersWrite];
        Ok((token != "anon").then(|| honig::Granted { value: token.to_owned(), scopes }))
    }

    fn list_orders(
        &self,
        _: ops::list_orders::Params,
        ctx: &api::Context<'_, ops::list_orders::Security<Self>>,
    ) -> impl Future<Output = Result<ops::list_orders::Response, api::ApiError>> + Send {
        // A secured operation sees who sent the request and not an `Option`.
        let ops::list_orders::Security::Pat(who) = &ctx.security;
        assert!(!who.is_empty());
        ok(ops::list_orders::Response::NoContent)
    }
    fn create_order(
        &self,
        _: ops::create_order::Params,
        _: &api::Context<'_, ops::create_order::Security<Self>>,
    ) -> impl Future<Output = Result<ops::create_order::Response, api::ApiError>> + Send {
        ok(ops::create_order::Response::NoContent)
    }
    fn open(
        &self,
        _: ops::open::Params,
        _: &api::Context<'_>,
    ) -> impl Future<Output = Result<ops::open::Response, api::ApiError>> + Send {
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

/// A server whose handler refuses every token it sees: it was revoked after `verify_pat` checked it.
struct Revoked;

impl api::Api for Revoked {
    type Pat = ();
    async fn verify_pat(
        &self,
        _: &str,
        _: &api::Request,
    ) -> Result<Option<honig::Granted<(), PatScope>>, api::ApiError> {
        Ok(Some(honig::Granted { value: (), scopes: vec![PatScope::OrdersRead, PatScope::OrdersWrite] }))
    }

    fn list_orders(
        &self,
        _: ops::list_orders::Params,
        _: &api::Context<'_, ops::list_orders::Security<Self>>,
    ) -> impl Future<Output = Result<ops::list_orders::Response, api::ApiError>> + Send {
        std::future::ready(Err(api::ApiError::new(honig::http::StatusCode::UNAUTHORIZED, "the token was revoked")))
    }
    fn create_order(
        &self,
        _: ops::create_order::Params,
        _: &api::Context<'_, ops::create_order::Security<Self>>,
    ) -> impl Future<Output = Result<ops::create_order::Response, api::ApiError>> + Send {
        ok(ops::create_order::Response::NoContent)
    }
    fn open(
        &self,
        _: ops::open::Params,
        _: &api::Context<'_>,
    ) -> impl Future<Output = Result<ops::open::Response, api::ApiError>> + Send {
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
    let service = api::Server::new(Server::new()).error_response(with_request_id).into_service();
    let mut req = honig::__private::new_request("GET", "/orders".to_owned(), vec![]).unwrap();
    req.headers_mut().append("x-request-id", honig::http::HeaderValue::from_static("7f3a"));
    let resp = honig::block_on(service.handle(req));
    assert_eq!(resp.status().as_u16(), 401);
    let body: serde_json::Value = serde_json::from_slice(resp.body().bytes()).unwrap();
    assert_eq!(body["instance"], "urn:request:7f3a");
    assert_eq!(body["status"], 401);
}
