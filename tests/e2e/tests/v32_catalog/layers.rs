//! Layers: one router of the catalog, built from named layers. Inside the server a timeout and a rate limit. Outside
//! CORS, a limit on every request and the address of the client behind a proxy.

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use hmac::{Hmac, KeyInit as _, Mac as _};
use honig::__private::new_request;
use honig::Body;
use honig::ErrorResponses;
use honig::Granted;
use honig::OperationRequest;
use honig::http::{HeaderValue, StatusCode, header};
use sha2::Digest as _;
use sha2::Sha256;
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq as _;

use axum::extract::ConnectInfo;
use shop::api::internal::{self as api, operations as ops, server::Credential, types};
use tower::ServiceExt;

use super::Shop;

/// A request inside the catalog's server.
type Request = api::OperationRequest<Shop>;

// ANCHOR: router
/// The catalog under its base path. A request passes the layers inside the server top to bottom. Of the layers outside, the last one added runs
/// first.
pub(super) fn router(catalog: Arc<Shop>, settings: Settings) -> axum::Router {
    let server = api::Server::new(catalog)
        // ANCHOR: inside
        .operation_layer(tower::timeout::TimeoutLayer::new(Duration::from_secs(10)))
        .operation_layer(rate_limit(settings.store, settings.per_minute));
    // ANCHOR_END: inside
    let errors = server.errors();
    let service = server.into_service();
    axum::Router::new()
        .nest_service("/api/internal/v1", service)
        // ANCHOR: outside
        .layer(
            tower_http::cors::CorsLayer::new()
                .allow_origin([HeaderValue::from_static("https://shop.example.com")])
                .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]),
        )
        .layer(
            tower::ServiceBuilder::new()
                .layer(axum::error_handling::HandleErrorLayer::new(outer_error(errors)))
                .load_shed()
                .concurrency_limit(settings.in_flight),
        )
        .layer(client_addr(settings.proxies))
    // ANCHOR_END: outside
}

/// What `router` limits and whom it trusts.
pub(super) struct Settings {
    /// Where `rate_limit` counts.
    pub store: Arc<dyn Store>,
    /// The cost that one sender may spend in a minute.
    pub per_minute: u32,
    /// The requests of every route that run at once. One more gets `503`.
    pub in_flight: usize,
    /// The addresses of your reverse proxies.
    pub proxies: Vec<IpAddr>,
}
// ANCHOR_END: router

impl Default for Settings {
    fn default() -> Self {
        Self { store: Arc::new(Memory::default()), per_minute: 600, in_flight: 512, proxies: vec![] }
    }
}

// ANCHOR: rate-limit
/// At most `per_minute` of cost per sender and minute. Past it the answer is `429` in the error schema.
fn rate_limit(
    store: Arc<dyn Store>,
    per_minute: u32,
) -> tower::filter::FilterLayer<impl Fn(Request) -> Result<Request, api::ApiError> + Clone> {
    tower::filter::FilterLayer::new(move |req: Request| {
        if store.add(&sender(&req), cost(req.operation())) <= per_minute {
            return Ok(req);
        }
        Err(api::ApiError::new(StatusCode::TOO_MANY_REQUESTS, &types::Error::new("rate limit exceeded"))
            .with_header(header::RETRY_AFTER, HeaderValue::from_static("60")))
    })
}

/// Who sent a request, as `rate_limit` counts it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Sender {
    /// The SHA-256 of the API key that it presented, so that the store keeps no key.
    Key([u8; 32]),
    /// The address of a sender without an API key, such as the warehouse with its client certificate.
    Address(Option<IpAddr>),
}

fn sender(req: &Request) -> Sender {
    let key = api::server::credentials(req).into_iter().find_map(|credential| match credential {
        Credential::Bearer(key) | Credential::Staff(key) => Some(key),
        Credential::Warehouse => None,
    });
    match key {
        Some(key) => Sender::Key(sha2::Sha256::digest(key).into()),
        None => Sender::Address(honig::peer(req.extensions()).map(|address| address.ip())),
    }
}

/// The cost of a write.
const WRITE: u32 = 5;

/// What a request of `operation` costs: a write more than a query. The match lists every operation, so one added to
/// the description fails to compile here until you decide its cost.
const fn cost(operation: ops::Operation) -> u32 {
    match operation {
        ops::Operation::CreateProduct
        | ops::Operation::DeleteProduct
        | ops::Operation::PutProductPhoto
        | ops::Operation::ImportProducts
        | ops::Operation::PutLabel
        | ops::Operation::CreateExport
        | ops::Operation::ReportStock => WRITE,
        ops::Operation::ListProducts
        | ops::Operation::GetProduct
        | ops::Operation::ExportProducts
        | ops::Operation::StreamProductEvents
        | ops::Operation::GetProductPhoto => 1,
    }
}
// ANCHOR_END: rate-limit

/// Where `rate_limit` counts. A replica that counts on its own lets the limit through once per replica, and a deploy
/// resets it. In production keep the counts in a store that every replica shares, such as Redis.
pub(super) trait Store: Send + Sync {
    /// Adds `cost` to what `sender` spent in the current minute and returns the sum.
    fn add(&self, sender: &Sender, cost: u32) -> u32;
}

/// The counts in memory, for one replica: the start of the current minute and what each sender spent in it.
#[derive(Default)]
pub(super) struct Memory(Mutex<(Option<Instant>, BTreeMap<Sender, u32>)>);

impl Store for Memory {
    fn add(&self, sender: &Sender, cost: u32) -> u32 {
        let mut counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (start, spent) = &mut *counts;
        if !start.is_some_and(|start| start.elapsed() < Duration::from_secs(60)) {
            *start = Some(Instant::now());
            spent.clear();
        }
        let total = spent.entry(sender.clone()).or_default();
        *total = total.saturating_add(cost);
        *total
    }
}

// ANCHOR: outer-error
/// Answers the error of a layer outside the server, such as a full queue, in the error schema of the description, so
/// that a client decodes it as its typed error. It is `503`: the server itself did not answer.
fn outer_error(
    errors: ErrorResponses<ops::Operation>,
) -> impl Fn(tower::BoxError) -> std::future::Ready<api::Response> + Clone {
    move |e| std::future::ready(errors.response(StatusCode::SERVICE_UNAVAILABLE, e.to_string()))
}
// ANCHOR_END: outer-error

/// Finds the address of the client behind your reverse proxies and attaches it as `honig::ClientAddr`. `proxies` are
/// their addresses. The header counts only on a connection from one of them. The client is the last hop of
/// `X-Forwarded-For` that is no proxy of yours: every hop before it is text that the client itself may have sent.
fn client_addr(
    proxies: Vec<IpAddr>,
) -> tower::util::MapRequestLayer<impl Fn(axum::extract::Request) -> axum::extract::Request + Clone> {
    tower::util::MapRequestLayer::new(move |mut req: axum::extract::Request| {
        let connection = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|info| info.0.ip());
        if connection.is_some_and(|proxy| proxies.contains(&proxy)) {
            let forwarded = req.headers().get_all("x-forwarded-for").iter().filter_map(|value| value.to_str().ok());
            let mut hops =
                forwarded.flat_map(|value| value.split(',')).filter_map(|hop| hop.trim().parse::<IpAddr>().ok());
            if let Some(client) = hops.rfind(|hop| !proxies.contains(hop)) {
                // The header has no port.
                req.extensions_mut().insert(honig::ClientAddr(SocketAddr::new(client, 0)));
            }
        }
        req
    })
}

/// The router with `settings`, over an empty catalog.
pub(super) fn shop(settings: Settings) -> axum::Router {
    router(Arc::new(Shop::default()), settings)
}

/// Sends `req` from `from` to the router, as `into_make_service_with_connect_info` would.
async fn send(router: axum::Router, mut req: axum::extract::Request, from: [u8; 4]) -> axum::response::Response {
    req.extensions_mut().insert(ConnectInfo(SocketAddr::from((from, 4000))));
    router.oneshot(req).await.unwrap()
}

async fn get(router: axum::Router, path: &str) -> axum::http::Response<axum::body::Body> {
    let req = axum::http::Request::get(path)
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
        axum::http::Request::get("/api/internal/v1/products")
            .header("Authorization", format!("Bearer {key}"))
            .body(axum::body::Body::empty())
            .unwrap()
    };
    let create = axum::http::Request::post("/api/internal/v1/products")
        .header("Authorization", "Bearer secret")
        .header("Content-Type", "application/json")
        .body(axum::body::Body::from(serde_json::to_vec(&super::honey()).unwrap()))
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
        axum::http::Request::post("/api/internal/v1/stock")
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
        let mut req = axum::http::Request::get("/api/internal/v1/products")
            .header("x-forwarded-for", forwarded)
            .body(axum::body::Body::empty())
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from((from, 4000))));
        let layer = tower::Layer::layer(
            &client_addr(vec![proxy]),
            tower::service_fn(|req: axum::extract::Request| {
                std::future::ready(Ok::<_, std::convert::Infallible>(
                    honig::peer(req.extensions()).map(|addr| addr.ip().to_string()),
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
static NAMED: std::sync::Mutex<Vec<Option<ops::Operation>>> = std::sync::Mutex::new(vec![]);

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

// ANCHOR: signed-body
/// The key that the sender and the receiver share. A real one comes from the configuration.
const SIGNING_KEY: &[u8] = b"a key of at least 32 random bytes";
/// How far the time of a signature may be from now. An older request is a replay.
const TOLERANCE: Duration = Duration::from_secs(5 * 60);

/// Returns the HMAC-SHA256 of a request over `id.timestamp.body`.
fn mac(id: &[u8], timestamp: &[u8], body: &[u8]) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(SIGNING_KEY).expect("HMAC accepts a key of any length");
    for part in [id, b".", timestamp, b".", body] {
        mac.update(part);
    }
    mac
}

/// Returns the seconds since the Unix epoch.
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Signs a request in the transport of a client, where the request is final and includes the body.
pub(super) fn sign(mut req: api::Request) -> api::Request {
    static SENT: AtomicU64 = AtomicU64::new(0);
    let id = format!("msg_{}_{}", now(), SENT.fetch_add(1, Ordering::Relaxed));
    let timestamp = now().to_string();
    let signature = mac(id.as_bytes(), timestamp.as_bytes(), req.body().bytes()).finalize().into_bytes();
    let signature = format!("v1,{}", BASE64_STANDARD.encode(signature));
    for (name, value) in [("webhook-id", id), ("webhook-timestamp", timestamp), ("webhook-signature", signature)] {
        req.headers_mut().insert(name, HeaderValue::try_from(value).expect("the value is ASCII"));
    }
    req
}

/// Verifies the signature of a request over its body. The filter owns the request, so it collects the body itself.
/// The operation then decodes the same bytes and collects nothing again.
pub(super) async fn verify<Id, V>(mut req: OperationRequest<Id, V>) -> Result<OperationRequest<Id, V>, api::ApiError> {
    let header = |name| req.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    let (id, timestamp, signature) = (header("webhook-id"), header("webhook-timestamp"), header("webhook-signature"));
    let fresh = timestamp.parse::<u64>().is_ok_and(|t| now().abs_diff(t) <= TOLERANCE.as_secs());
    let mac = mac(id.as_bytes(), timestamp.as_bytes(), honig::read_body(&mut req).await?);
    // The header may carry several signatures, one per key in use: any of them may match.
    let signed = (signature.split(' '))
        .filter_map(|s| s.strip_prefix("v1,"))
        .filter_map(|s| BASE64_STANDARD.decode(s).ok())
        .any(|s| mac.clone().verify_slice(&s).is_ok());
    if fresh && signed {
        Ok(req)
    } else {
        Err(api::ApiError::new(StatusCode::UNAUTHORIZED, &types::Error::new("invalid signature")))
    }
}
// ANCHOR_END: signed-body

#[tokio::test]
async fn a_guard_checks_a_signature_over_the_body_that_the_operation_then_decodes() {
    use api::operations::create_product;
    let client = |tamper: fn(api::Request) -> api::Request| {
        // ANCHOR: read-body
        let service = api::Server::new(Shop::default())
            .operation_layer(tower::filter::AsyncFilterLayer::new(verify))
            .into_service();
        // ANCHOR_END: read-body
        api::Client::new("", crate::support::loopback(move |req| service.handle(tamper(sign(req)))))
            .unwrap()
            .with_bearer("secret")
    };
    let created = client(|req| req).create_product(create_product::Params::new(super::honey())).await;
    assert!(matches!(created, Ok(create_product::Response::Created(_))), "{created:?}");
    let tampered = |mut req: api::Request| {
        *req.body_mut() = Body::new(b"{}".to_vec());
        req
    };
    // Signed right, but longer ago than the tolerance: a replay.
    let stale = |mut req: api::Request| {
        let id = req.headers()["webhook-id"].clone();
        let timestamp = (now() - TOLERANCE.as_secs() - 1).to_string();
        let signature = mac(id.as_bytes(), timestamp.as_bytes(), req.body().bytes()).finalize().into_bytes();
        let signature = format!("v1,{}", BASE64_STANDARD.encode(signature));
        req.headers_mut().insert("webhook-timestamp", HeaderValue::try_from(timestamp).unwrap());
        req.headers_mut().insert("webhook-signature", HeaderValue::try_from(signature).unwrap());
        req
    };
    for refused in [tampered as fn(_) -> _, stale] {
        let refused = client(refused).create_product(create_product::Params::new(super::honey())).await;
        assert!(
            matches!(
                refused,
                Ok(create_product::Response::Default { status: create_product::DefaultStatus::Unauthorized, .. })
            ),
            "{refused:?}"
        );
    }
}

// ANCHOR: any-api
type Counts = Arc<std::sync::Mutex<std::collections::BTreeMap<&'static str, u32>>>;

/// A tower layer for any Honig server: it counts the requests of each operation. `O` is the generated `Operation`
/// of the API that it serves, and the layer labels the count with its name.
fn count_by_operation<O: honig::Operation, V>(
    counts: Counts,
) -> tower::util::MapRequestLayer<impl Fn(OperationRequest<O, V>) -> OperationRequest<O, V> + Clone> {
    tower::util::MapRequestLayer::new(move |req: OperationRequest<O, V>| {
        // A count that a panic interrupted is still a count.
        let mut counts = counts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *counts.entry(req.operation().name()).or_default() += 1;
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
    ) -> Result<Option<Granted<(), e2e::v32_scopes::api::operations::BearerScope>>, api::ApiError> {
        let scopes = vec![e2e::v32_scopes::api::operations::BearerScope::OrdersRead];
        Ok(bool::from(token.as_bytes().ct_eq(b"read")).then_some(Granted::new((), scopes)))
    }

    async fn list_orders(
        &self,
        _: e2e::v32_scopes::api::operations::list_orders::Request<Self>,
    ) -> Result<e2e::v32_scopes::api::operations::list_orders::Response, api::ApiError> {
        Ok(e2e::v32_scopes::api::operations::list_orders::Response::NoContent)
    }
    async fn create_order(
        &self,
        _: e2e::v32_scopes::api::operations::create_order::Request<Self>,
    ) -> Result<e2e::v32_scopes::api::operations::create_order::Response, api::ApiError> {
        Ok(e2e::v32_scopes::api::operations::create_order::Response::NoContent)
    }
    async fn list_refunds(
        &self,
        _: e2e::v32_scopes::api::operations::list_refunds::Request<Self>,
    ) -> Result<e2e::v32_scopes::api::operations::list_refunds::Response, api::ApiError> {
        Ok(e2e::v32_scopes::api::operations::list_refunds::Response::NoContent)
    }
    async fn create_refund(
        &self,
        _: e2e::v32_scopes::api::operations::create_refund::Request<Self>,
    ) -> Result<e2e::v32_scopes::api::operations::create_refund::Response, api::ApiError> {
        Ok(e2e::v32_scopes::api::operations::create_refund::Response::NoContent)
    }
    async fn open(
        &self,
        _: e2e::v32_scopes::api::operations::open::Request,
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
    assert_eq!(orders.handle(req).await.status().as_u16(), 204);
    let seen: Vec<(&str, u32)> = counts.lock().unwrap().iter().map(|(k, v)| (*k, *v)).collect();
    assert_eq!(seen, [("list_orders", 1), ("list_products", 1)]);
}

/// An operation layer gets the operation and what the server matched in its request, not in the extensions: the table
/// of the extensions stays empty.
#[tokio::test]
async fn an_operation_layer_finds_no_extensions() {
    let seen = Arc::new(Mutex::new(None));
    let record = Arc::clone(&seen);
    let layer = tower::filter::FilterLayer::new(move |req: Request| {
        *record.lock().unwrap() = Some((req.operation(), req.extensions().len()));
        Ok::<_, api::ApiError>(req)
    });
    let service = api::Server::new(Shop::default()).operation_layer(layer).into_service();
    let mut req = new_request("GET", "/api/internal/v1/products".to_owned(), vec![]).unwrap();
    req.headers_mut().insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer secret"));
    assert_eq!(service.handle(req).await.status(), StatusCode::OK);
    assert_eq!(*seen.lock().unwrap(), Some((ops::Operation::ListProducts, 0)));
}
