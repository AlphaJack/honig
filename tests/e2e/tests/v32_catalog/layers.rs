//! Layers: the router of `shop::layers`, a signature over the body and one tower layer for any API.

use honig::__private::new_request;
use honig::Body;
use honig::Granted;
use honig::http::{HeaderValue, StatusCode, header};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq as _;

use axum::extract::ConnectInfo;
use shop::api::internal::{self as api, operations as ops, types};
use tower::ServiceExt;

use super::Shop;
use shop::layers::{ClientIp, Counts, Settings, WRITE, client_ip, count_by_operation, router};
use shop::webhooks::{Key, TOLERANCE, sign, signature, verify};

/// The router with `settings`, over an empty catalog.
pub(super) fn shop(settings: Settings) -> axum::Router {
    let shop = Shop::default().with_service_token("service".to_owned()).with_proxy_secret("proxy-secret".to_owned());
    router(Arc::new(shop), settings)
}

/// Sends `req` from `from` to the router, as `into_make_service_with_connect_info` would.
async fn send(router: axum::Router, mut req: axum::extract::Request, from: [u8; 4]) -> axum::response::Response {
    req.extensions_mut().insert(ConnectInfo(SocketAddr::from((from, 4000))));
    router.oneshot(req).await.unwrap()
}

async fn get(router: axum::Router, path: &str) -> http::Response<axum::body::Body> {
    let req = http::Request::get(path)
        .header("host", "localhost")
        .header("Authorization", "Bearer secret")
        .header("Origin", "https://shop.example.com")
        .body(axum::body::Body::empty())
        .unwrap();
    router.oneshot(req).await.unwrap()
}

async fn text(resp: axum::response::Response) -> String {
    String::from_utf8(axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap()
}

#[tokio::test]
async fn the_router_serves_the_api_to_the_origin_of_the_shop() {
    let products = get(shop(Settings::default()), "/api/internal/v1/products").await;
    assert_eq!(products.status(), 200);
    assert_eq!(products.headers()["access-control-allow-origin"], "https://shop.example.com");
    let unknown = get(shop(Settings::default()), "/api/internal/v1/nothing-here").await;
    assert_eq!(unknown.status(), 404);
    assert!(text(unknown).await.starts_with("{\"message\":"));
}

#[tokio::test]
async fn a_full_server_answers_in_the_error_schema() {
    let full = get(shop(Settings { in_flight: 0, ..Settings::default() }), "/api/internal/v1/products").await;
    assert_eq!(full.status(), 503);
    let body = text(full).await;
    assert!(body.starts_with("{\"message\":") && body.contains("overloaded"), "{body}");
}

/// Each sender has its own count, and a write costs more than a query.
#[tokio::test]
async fn a_sender_over_the_limit_waits_and_another_goes_on() {
    let router = shop(Settings { per_minute: WRITE + 1, ..Settings::default() });
    let list = |key: &str| {
        http::Request::get("/api/internal/v1/products")
            .header("host", "localhost")
            .header("Authorization", format!("Bearer {key}"))
            .body(axum::body::Body::empty())
            .unwrap()
    };
    let create = http::Request::post("/api/internal/v1/products")
        .header("host", "localhost")
        .header("Authorization", "Bearer secret")
        .header("Content-Type", "application/json")
        .body(axum::body::Body::from(serde_json::to_vec(&super::shared::honey()).unwrap()))
        .unwrap();
    assert_eq!(router.clone().oneshot(create).await.unwrap().status(), 201, "a write costs 5 of 6");
    assert_eq!(router.clone().oneshot(list("secret")).await.unwrap().status(), 200, "a query 1");
    let refused = router.clone().oneshot(list("secret")).await.unwrap();
    assert_eq!(refused.status(), 429);
    assert_eq!(refused.headers()["retry-after"], "60");
    assert_eq!(router.oneshot(list("service")).await.unwrap().status(), 200, "another key, another count");
}

/// Behind the proxy each client has its own count, by the address that the proxy forwarded.
#[tokio::test]
async fn clients_behind_a_proxy_have_their_own_counts() {
    let proxy = [10, 0, 0, 1];
    let router = shop(Settings { per_minute: WRITE, proxies: vec![proxy.into()], ..Settings::default() });
    let stock = |client: &str| {
        http::Request::post("/api/internal/v1/stock")
            .header("host", "localhost")
            .header("x-proxy-secret", "proxy-secret")
            .header("x-client-verify", "SUCCESS")
            .header("x-client-subject", "warehouse")
            .header("x-forwarded-for", client)
            .header("Content-Type", "application/json")
            .body(axum::body::Body::from(r#"{"sku":"ACA-0500","jars":3}"#))
            .unwrap()
    };
    assert_eq!(send(router.clone(), stock("203.0.113.7"), proxy).await.status(), 204);
    assert_eq!(send(router.clone(), stock("203.0.113.7"), proxy).await.status(), 429, "the same client again");
    assert_eq!(send(router.clone(), stock("203.0.113.8"), proxy).await.status(), 204, "another client");
    // From an address that is no proxy, the header counts for nothing: the connection is the client.
    assert_eq!(send(router, stock("203.0.113.9"), [203, 0, 113, 7]).await.status(), 429);
}

#[tokio::test]
async fn the_client_is_the_last_hop_that_is_no_proxy() {
    let proxy: IpAddr = [10, 0, 0, 1].into();
    let request = async |from: [u8; 4], forwarded: &str| {
        let mut req = http::Request::get("/api/internal/v1/products")
            .header("host", "localhost")
            .header("x-forwarded-for", forwarded)
            .body(axum::body::Body::empty())
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from((from, 4000))));
        let layer = tower::Layer::layer(
            &client_ip(vec![proxy]),
            tower::service_fn(|req: axum::extract::Request| {
                std::future::ready(Ok::<_, std::convert::Infallible>(
                    req.extensions().get::<ClientIp>().map(|client| client.0.to_string()),
                ))
            }),
        );
        layer.oneshot(req).await.unwrap()
    };
    // The first hop is what the client claimed. The proxy appended the address that it saw.
    assert_eq!(request([10, 0, 0, 1], "1.2.3.4, 203.0.113.7").await.as_deref(), Some("203.0.113.7"));
    assert_eq!(request([10, 0, 0, 1], "203.0.113.7, 10.0.0.1").await.as_deref(), Some("203.0.113.7"));
    // A connection that does not come from the proxy: its header counts for nothing.
    assert_eq!(request([198, 51, 100, 9], "1.2.3.4").await.as_deref(), Some("198.51.100.9"));
}

/// The operation of each refusal that `Named` answered.
static NAMED: Mutex<Vec<Option<ops::Operation>>> = Mutex::new(vec![]);

/// A catalog that records the operation of each refusal.
struct Named;

impl api::Api for Named {
    type Bearer = ();

    fn error_response(rejection: &api::RejectedRequest) -> types::Error {
        NAMED.lock().unwrap().push(rejection.operation);
        super::shared::error_body(rejection)
    }

    async fn verify_bearer(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<Granted<(), ops::BearerScope>>, api::ApiError> {
        let staff = bool::from(token.as_bytes().ct_eq(shop::TOKEN.as_bytes()));
        Ok(staff.then(|| Granted::new((), vec![ops::BearerScope::Staff])))
    }

    not_here!(
        list_products,
        create_product,
        get_product,
        export_products,
        create_export,
        delete_product,
        get_product_photo,
        put_product_photo;
        stream_product_events
    );
    no_back_office!();
}

/// A refusal carries its operation as the generated enum, and a request that no operation matches carries none.
#[tokio::test]
async fn a_rejection_names_its_operation() {
    let service = api::Server::new(Named).into_service();
    for path in ["/api/internal/v1/products/not-a-number", "/api/internal/v1/nowhere"] {
        let req = new_request("GET", path.to_owned(), vec![]).unwrap();
        service.handle(req).await;
    }
    assert_eq!(*NAMED.lock().unwrap(), [Some(ops::Operation::GetProduct), None]);
}

/// The key that the sender and the server of the signature tests share.
const KEY: Key = [7; 32];

#[tokio::test]
async fn a_guard_checks_a_signature_over_the_body_that_the_operation_then_decodes() {
    use api::operations::create_product;
    let client = |tamper: fn(api::Request) -> api::Request| {
        let service = api::Server::new(Shop::default())
            .operation_layer(tower::filter::AsyncFilterLayer::new(|req| verify(KEY, req)))
            .into_service();
        api::Client::new("", crate::support::loopback(move |req| service.handle(tamper(sign(&KEY, req)))))
            .unwrap()
            .with_bearer("secret")
    };
    let created = client(|req| req).create_product(create_product::Params::new(super::shared::honey())).await;
    assert!(matches!(created, Ok(create_product::Response::Created(_))), "{created:?}");
    let tampered: fn(api::Request) -> api::Request = |mut req| {
        *req.body_mut() = Body::new(b"{}".to_vec());
        req
    };
    // Signed right, but longer ago than the tolerance: a replay.
    let stale = |mut req: api::Request| {
        let id = req.headers()["webhook-id"].clone();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let timestamp = (now - TOLERANCE.as_secs() - 1).to_string();
        let signature = signature(&KEY, id.to_str().unwrap(), &timestamp, req.body().bytes());
        req.headers_mut().insert("webhook-timestamp", HeaderValue::try_from(timestamp).unwrap());
        req.headers_mut().insert("webhook-signature", HeaderValue::try_from(signature).unwrap());
        req
    };
    // Signed right and in time, with the ID and the time of a request that the server accepted: a replay.
    let replayed = |mut req: api::Request| {
        static SIGNED_AT: OnceLock<HeaderValue> = OnceLock::new();
        let timestamp = SIGNED_AT.get_or_init(|| req.headers()["webhook-timestamp"].clone()).clone();
        let signature = signature(&KEY, "msg_replayed", timestamp.to_str().unwrap(), req.body().bytes());
        req.headers_mut().insert("webhook-id", HeaderValue::from_static("msg_replayed"));
        req.headers_mut().insert("webhook-timestamp", timestamp);
        req.headers_mut().insert("webhook-signature", HeaderValue::try_from(signature).unwrap());
        req
    };
    let created = client(replayed).create_product(create_product::Params::new(super::shared::honey())).await;
    assert!(matches!(created, Ok(create_product::Response::Created(_))), "{created:?}");
    for refused in [tampered, stale, replayed] {
        let refused = client(refused).create_product(create_product::Params::new(super::shared::honey())).await;
        assert!(
            matches!(
                refused,
                Ok(create_product::Response::Default { status: create_product::DefaultStatus::UNAUTHORIZED, .. })
            ),
            "{refused:?}"
        );
    }
}

/// The scopes fixture: a second API for the same layer.
struct Orders;

impl e2e::v32_scopes::api::Api for Orders {
    type Bearer = ();
    /// The one token is `read`, and it grants `orders:read`.
    async fn verify_bearer(
        &self,
        token: &str,
        _: &e2e::v32_scopes::api::Request,
    ) -> Result<Option<Granted<(), e2e::v32_scopes::api::operations::BearerScope>>, api::ApiError> {
        let scopes = vec![e2e::v32_scopes::api::operations::BearerScope::OrdersRead];
        Ok(bool::from(token.as_bytes().ct_eq(b"read")).then_some(Granted::new((), scopes)))
    }

    async fn list_orders(
        &self,
        req: e2e::v32_scopes::api::operations::list_orders::Request<Self>,
    ) -> Result<e2e::v32_scopes::api::operations::list_orders::Response, api::ApiError> {
        Ok(e2e::v32_scopes::api::operations::list_orders::Response::Ok(req.params.lang.unwrap_or_default()))
    }
    async fn create_order(
        &self,
        req: e2e::v32_scopes::api::operations::create_order::Request<Self>,
    ) -> Result<e2e::v32_scopes::api::operations::create_order::Response, api::ApiError> {
        Ok(e2e::v32_scopes::api::operations::create_order::Response::Ok(req.params.lang.unwrap_or_default()))
    }
    async fn list_refunds(
        &self,
        req: e2e::v32_scopes::api::operations::list_refunds::Request<Self>,
    ) -> Result<e2e::v32_scopes::api::operations::list_refunds::Response, api::ApiError> {
        Ok(e2e::v32_scopes::api::operations::list_refunds::Response::Ok(req.params.lang.unwrap_or_default()))
    }
    async fn create_refund(
        &self,
        req: e2e::v32_scopes::api::operations::create_refund::Request<Self>,
    ) -> Result<e2e::v32_scopes::api::operations::create_refund::Response, api::ApiError> {
        Ok(e2e::v32_scopes::api::operations::create_refund::Response::Ok(req.params.lang.unwrap_or_default()))
    }
    async fn open(
        &self,
        req: e2e::v32_scopes::api::operations::open::Request,
    ) -> Result<e2e::v32_scopes::api::operations::open::Response, api::ApiError> {
        Ok(e2e::v32_scopes::api::operations::open::Response::Ok(req.params.lang.unwrap_or_default()))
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
    let service =
        api::Server::new(Shop::default()).operation_layer(count_by_operation(Arc::clone(&counts))).into_service();
    let catalog = axum::Router::new().fallback_service(service);
    assert_eq!(get(catalog, "/api/internal/v1/products").await.status(), 200);
    assert_eq!(counts.lock().unwrap_or_else(std::sync::PoisonError::into_inner)["list_products"], 1);
}

/// One tower layer on two APIs: each request is counted under its own API's operation.
#[tokio::test]
async fn one_tower_layer_serves_any_api() {
    let counts = Counts::default();
    let service =
        api::Server::new(Shop::default()).operation_layer(count_by_operation(Arc::clone(&counts))).into_service();
    let catalog = axum::Router::new().fallback_service(service);
    let orders = e2e::v32_scopes::api::Server::new(Orders)
        .operation_layer(count_by_operation(Arc::clone(&counts)))
        .into_service();
    assert_eq!(get(catalog, "/api/internal/v1/products").await.status(), 200);
    let mut req = new_request("GET", "/orders".to_owned(), vec![]).unwrap();
    req.headers_mut().append("authorization", HeaderValue::from_static("Bearer read"));
    assert_eq!(orders.handle(req).await.status().as_u16(), 200);
    let seen: Vec<(&str, u32)> = counts.lock().unwrap().iter().map(|(k, v)| (*k, *v)).collect();
    assert_eq!(seen, [("list_orders", 1), ("list_products", 1)]);
}

/// An operation layer gets the operation and what the server matched in its request, not in the extensions: the table
/// of the extensions stays empty.
#[tokio::test]
async fn an_operation_layer_finds_no_extensions() {
    let seen = Arc::new(Mutex::new(None));
    let record = Arc::clone(&seen);
    let layer = tower::filter::FilterLayer::new(move |req: api::OperationRequest<Shop>| {
        *record.lock().unwrap() = Some((req.operation(), req.extensions().len()));
        Ok::<_, api::ApiError>(req)
    });
    let service = api::Server::new(Shop::default()).operation_layer(layer).into_service();
    let mut req = new_request("GET", "/api/internal/v1/products".to_owned(), vec![]).unwrap();
    req.headers_mut().insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer secret"));
    assert_eq!(service.handle(req).await.status(), StatusCode::OK);
    assert_eq!(*seen.lock().unwrap(), Some((ops::Operation::ListProducts, 0)));
}
