//! Layers: the limits of tower inside the server, a rate limit as a filter, your own error bodies and tower-http
//! outside.

use honig::http::{HeaderValue, StatusCode, header};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use subtle::ConstantTimeEq as _;

use axum::response::IntoResponse;
use shop::api::internal::{self as api, operations as ops, types};
use tower::ServiceExt;

use super::Shop;

// ANCHOR: inside
/// Limits that answer in the description's error schema: a `503` once a request lasts too long or too many run.
fn limited() -> axum::Router {
    api::Server::new(Shop::default())
        .operation_layer(tower::timeout::TimeoutLayer::new(Duration::from_secs(10)))
        .operation_layer(tower::load_shed::LoadShedLayer::new())
        .operation_layer(tower::limit::ConcurrencyLimitLayer::new(64))
        .into_router()
}
// ANCHOR_END: inside

// ANCHOR: rate-limit
/// At most `limit` requests. A real limiter keys its count by sender and time window. It keeps it in the same way in
/// an `Arc` because the layer is cloned for every request.
fn rate_limited(limit: u32) -> axum::Router {
    let used = Arc::new(AtomicU32::new(0));
    api::Server::new(Shop::default())
        .operation_layer(tower::filter::FilterLayer::new(move |req: api::Request| {
            if used.fetch_add(1, Ordering::Relaxed) < limit {
                return Ok(req);
            }
            Err(api::ApiError::new(StatusCode::TOO_MANY_REQUESTS, &types::Error::new("rate limit exceeded"))
                .with_header(header::RETRY_AFTER, HeaderValue::from_static("60")))
        }))
        .into_router()
}
// ANCHOR_END: rate-limit

// ANCHOR: per-operation
/// Writes cost more than queries: only `createProduct`, `deleteProduct`, `putProductPhoto`, `importProducts`,
/// `putLabel` and `createExport` are limited. The match
/// lists every operation, so one added to the description fails to compile here until you decide its limit.
fn writes_limited(limit: u32) -> axum::Router {
    let used = Arc::new(AtomicU32::new(0));
    api::Server::new(Shop::default())
        .operation_layer(tower::filter::FilterLayer::new(move |req: api::Request| {
            let limited = match req.extensions().get::<api::Operation>() {
                Some(
                    api::Operation::CreateProduct
                    | api::Operation::DeleteProduct
                    | api::Operation::PutProductPhoto
                    | api::Operation::ImportProducts
                    | api::Operation::PutLabel
                    | api::Operation::CreateExport,
                ) => true,
                Some(
                    api::Operation::ListProducts
                    | api::Operation::GetProduct
                    | api::Operation::ExportProducts
                    | api::Operation::StreamProductEvents
                    | api::Operation::GetProductPhoto
                    | api::Operation::ReportStock,
                )
                | None => false,
            };
            if limited && used.fetch_add(1, Ordering::Relaxed) >= limit {
                return Err(api::ApiError::new(StatusCode::TOO_MANY_REQUESTS, &types::Error::new("too many writes")));
            }
            Ok(req)
        }))
        .into_router()
}
// ANCHOR_END: per-operation

// ANCHOR: outside
/// tower-http layers outside the router. A layer outside that answers on its own renders the error schema of the
/// description with `errors()`. Here it answers for a path that the description does not declare.
fn with_cors() -> axum::Router {
    let server = api::Server::new(Shop::default());
    let errors = server.errors();
    server
        .into_router()
        .fallback(move || std::future::ready(errors.response(StatusCode::NOT_FOUND, "no such page").into_response()))
        .layer(tower_http::cors::CorsLayer::permissive())
}
// ANCHOR_END: outside

async fn get(router: axum::Router, path: &str) -> axum::http::Response<axum::body::Body> {
    let req = axum::http::Request::get(path)
        .header("Authorization", "Bearer secret")
        .header("Origin", "https://shop.example.com")
        .body(axum::body::Body::empty())
        .unwrap();
    router.oneshot(req).await.unwrap()
}

#[tokio::test]
async fn the_limits_let_a_request_through() {
    assert_eq!(get(limited(), "/api/internal/v1/products").await.status(), 200);
}

#[tokio::test]
async fn the_guard_refuses_past_the_limit() {
    let router = rate_limited(1);
    assert_eq!(get(router.clone(), "/api/internal/v1/products").await.status(), 200);
    let refused = get(router, "/api/internal/v1/products").await;
    assert_eq!(refused.status(), 429);
    assert_eq!(refused.headers()["retry-after"], "60");
}

#[tokio::test]
async fn only_the_operation_that_the_guard_names_is_limited() {
    let router = writes_limited(0);
    assert_eq!(get(router.clone(), "/api/internal/v1/products").await.status(), 200, "a GET");
    let post = axum::http::Request::post("/api/internal/v1/products")
        .header("Authorization", "Bearer secret")
        .header("Content-Type", "application/json")
        .body(axum::body::Body::from(r#"{"kind":"course","name":"Queen rearing"}"#))
        .unwrap();
    assert_eq!(router.oneshot(post).await.unwrap().status(), 429, "a write");
}

/// The operation of each refusal that `Named` answered.
static NAMED: std::sync::Mutex<Vec<Option<api::Operation>>> = std::sync::Mutex::new(vec![]);

/// A catalog that records the operation of each refusal.
struct Named;

impl api::Api for Named {
    type Bearer = ();

    fn error_response(rejection: api::Rejection) -> api::Response {
        NAMED.lock().unwrap().push(rejection.operation);
        super::error_body(rejection)
    }

    async fn verify_bearer(
        &self,
        _: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<(), ops::BearerScope>>, api::ApiError> {
        Ok(None)
    }

    not_here!(
        list_products,
        create_product,
        get_product,
        export_products,
        create_export,
        delete_product,
        get_product_photo,
        put_product_photo,
        stream_product_events
    );
    no_back_office!();
}

/// A refusal carries its operation as the generated enum, and a request that no operation matches carries none.
#[tokio::test]
async fn a_rejection_names_its_operation() {
    let router = api::Server::new(Named).into_service();
    for path in ["/api/internal/v1/products/not-a-number", "/api/internal/v1/nowhere"] {
        let req = honig::__private::new_request("GET", path.to_owned(), vec![]).unwrap();
        router.handle(req).await;
    }
    assert_eq!(*NAMED.lock().unwrap(), [Some(api::Operation::GetProduct), None]);
}

#[tokio::test]
async fn layers_outside_answer_in_the_error_schema() {
    let resp = get(with_cors(), "/api/internal/v1/elsewhere").await;
    assert_eq!(resp.status(), 404);
    assert!(resp.headers().contains_key("access-control-allow-origin"));
}

// ANCHOR: signed-body
/// A signature over the body, as webhooks send. Here the signature is the body's length, a stand-in for an HMAC. The
/// filter owns the request, so it collects the body itself. The operation then decodes the same bytes and collects
/// nothing again.
async fn verify(mut req: api::Request) -> Result<api::Request, api::ApiError> {
    let len = honig::read_body(&mut req).await?.len();
    let ok = req.headers().get("x-signature").is_some_and(|v| v == len.to_string().as_str());
    if ok {
        Ok(req)
    } else {
        Err(api::ApiError::new(StatusCode::UNAUTHORIZED, &types::Error::new("invalid signature")))
    }
}
// ANCHOR_END: signed-body

#[test]
fn a_guard_checks_a_signature_over_the_body_that_the_operation_then_decodes() {
    use api::operations::create_product;
    let client = |sign: fn(usize) -> String| {
        // ANCHOR: read-body
        let service = api::Server::new(Shop::default())
            .operation_layer(tower::filter::AsyncFilterLayer::new(verify))
            .into_service();
        // ANCHOR_END: read-body
        // The client signs in its transport: the request is final there, body included.
        api::Client::new(crate::support::loopback(move |mut req: api::Request| {
            let signature = sign(req.body().bytes().len());
            req.headers_mut().append("x-signature", HeaderValue::try_from(signature).unwrap());
            service.handle(req)
        }))
        .with_bearer("secret")
    };
    let created =
        honig::block_on(client(|n| n.to_string()).create_product(create_product::Params::new(super::honey())));
    assert!(matches!(created, Ok(create_product::Response::Created(_))), "{created:?}");
    let refused =
        honig::block_on(client(|_| "0".to_owned()).create_product(create_product::Params::new(super::honey())));
    assert!(
        matches!(
            refused,
            Ok(create_product::Response::Default { status: create_product::DefaultStatus::Unauthorized, .. })
        ),
        "{refused:?}"
    );
}

// ANCHOR: any-api
type Counts = Arc<std::sync::Mutex<std::collections::BTreeMap<&'static str, u32>>>;

/// A tower layer for any Honig server: it counts the requests of each operation. `O` is the generated `Operation`
/// of the API that it serves. The layer gets it from the extensions and labels the count with its name.
fn count_by_operation<O: honig::Operation>(
    counts: Counts,
) -> tower::util::MapRequestLayer<impl Fn(honig::Request) -> honig::Request + Clone> {
    tower::util::MapRequestLayer::new(move |req: honig::Request| {
        if let Some(operation) = req.extensions().get::<O>() {
            // A count that a panic interrupted is still a count.
            let mut counts = counts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            *counts.entry(operation.name()).or_default() += 1;
        }
        req
    })
}
// ANCHOR_END: any-api

/// The scopes fixture: a second API for the same layer.
struct Orders;

impl e2e::v32_scopes::api::Api for Orders {
    type Bearer = ();
    /// The one token is `read`, and it grants `orders:read`.
    async fn verify_bearer(
        &self,
        token: &str,
        _: &e2e::v32_scopes::api::Request,
    ) -> Result<Option<honig::Granted<(), e2e::v32_scopes::api::server::BearerScope>>, api::ApiError> {
        let scopes = vec![e2e::v32_scopes::api::server::BearerScope::OrdersRead];
        Ok(bool::from(token.as_bytes().ct_eq(b"read")).then_some(honig::Granted { value: (), scopes }))
    }

    async fn list_orders(
        &self,
        _: e2e::v32_scopes::api::operations::list_orders::Params,
        _: e2e::v32_scopes::api::operations::list_orders::Security<Self>,
        _: &e2e::v32_scopes::api::Context<'_>,
    ) -> Result<e2e::v32_scopes::api::operations::list_orders::Response, api::ApiError> {
        Ok(e2e::v32_scopes::api::operations::list_orders::Response::NoContent)
    }
    async fn create_order(
        &self,
        _: e2e::v32_scopes::api::operations::create_order::Params,
        _: e2e::v32_scopes::api::operations::create_order::Security<Self>,
        _: &e2e::v32_scopes::api::Context<'_>,
    ) -> Result<e2e::v32_scopes::api::operations::create_order::Response, api::ApiError> {
        Ok(e2e::v32_scopes::api::operations::create_order::Response::NoContent)
    }
    async fn list_refunds(
        &self,
        _: e2e::v32_scopes::api::operations::list_refunds::Params,
        _: e2e::v32_scopes::api::operations::list_refunds::Security<Self>,
        _: &e2e::v32_scopes::api::Context<'_>,
    ) -> Result<e2e::v32_scopes::api::operations::list_refunds::Response, api::ApiError> {
        Ok(e2e::v32_scopes::api::operations::list_refunds::Response::NoContent)
    }
    async fn create_refund(
        &self,
        _: e2e::v32_scopes::api::operations::create_refund::Params,
        _: e2e::v32_scopes::api::operations::create_refund::Security<Self>,
        _: &e2e::v32_scopes::api::Context<'_>,
    ) -> Result<e2e::v32_scopes::api::operations::create_refund::Response, api::ApiError> {
        Ok(e2e::v32_scopes::api::operations::create_refund::Response::NoContent)
    }
    async fn open(
        &self,
        _: e2e::v32_scopes::api::operations::open::Params,
        _: &e2e::v32_scopes::api::Context<'_>,
    ) -> Result<e2e::v32_scopes::api::operations::open::Response, api::ApiError> {
        Ok(e2e::v32_scopes::api::operations::open::Response::NoContent)
    }
}

/// A panic while the counts were locked stops no later request from being counted.
#[tokio::test]
async fn a_count_goes_on_after_a_panic() {
    let counts = Counts::default();
    let held = Arc::clone(&counts);
    std::thread::spawn(move || {
        let _counts = held.lock();
        panic!("a request panicked while it held the counts");
    })
    .join()
    .unwrap_err();
    let catalog = api::Server::new(Shop::default())
        .operation_layer(count_by_operation::<api::Operation>(Arc::clone(&counts)))
        .into_router();
    assert_eq!(get(catalog, "/api/internal/v1/products").await.status(), 200);
    assert_eq!(counts.lock().unwrap_or_else(std::sync::PoisonError::into_inner)["list_products"], 1);
}

/// One tower layer on two APIs: each request is counted under its own API's operation.
#[tokio::test]
async fn one_tower_layer_serves_any_api() {
    let counts = Counts::default();
    let catalog = api::Server::new(Shop::default())
        .operation_layer(count_by_operation::<api::Operation>(Arc::clone(&counts)))
        .into_router();
    let orders = e2e::v32_scopes::api::Server::new(Orders)
        .operation_layer(count_by_operation::<e2e::v32_scopes::api::Operation>(Arc::clone(&counts)))
        .into_service();
    assert_eq!(get(catalog, "/api/internal/v1/products").await.status(), 200);
    let mut req = honig::__private::new_request("GET", "/orders".to_owned(), vec![]).unwrap();
    req.headers_mut().append("authorization", HeaderValue::from_static("Bearer read"));
    assert_eq!(orders.handle(req).await.status().as_u16(), 204);
    let seen: Vec<(&str, u32)> = counts.lock().unwrap().iter().map(|(k, v)| (*k, *v)).collect();
    assert_eq!(seen, [("list_orders", 1), ("list_products", 1)]);
}
