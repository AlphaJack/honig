//! Recipes: whole setups that combine the pieces of the other pages.

use honig::http::StatusCode;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use axum::extract::ConnectInfo;

use shop::api::internal::{self as api, operations as ops, types};
use tower::ServiceExt;

use super::Shop;
use super::auth::{Claims, Gated};

// ANCHOR: spa
/// A web app and its API on one port. The API lives under its base path `/v1`, so an unknown `/v1/...` path gets a
/// `404` in the error schema. Every other path serves the app: a file of `dist` or else its `index.html`, so that the
/// app's own router handles the path. `dist` is compiled into the binary, so the server ships as one file.
#[derive(rust_embed::Embed)]
#[folder = "dist"]
struct Dist;

async fn app(uri: axum::http::Uri) -> axum::response::Response {
    use axum::response::IntoResponse;
    let path = uri.path().trim_start_matches('/');
    match Dist::get(path).or_else(|| Dist::get("index.html")) {
        Some(file) => {
            ([(axum::http::header::CONTENT_TYPE, file.metadata.mimetype().to_owned())], file.data).into_response()
        }
        None => axum::http::StatusCode::NOT_FOUND.into_response(),
    }
}

fn web_app() -> axum::Router {
    let api = api::Server::new(Shop::default()).into_service();
    axum::Router::new().nest_service("/api/internal/v1", api).fallback(app)
}
// ANCHOR_END: spa

// ANCHOR: claims-layer
/// Your auth layer: it attaches the claims of a bearer token that `verify_token` accepts. A request without them goes
/// on, and the server answers it `401`.
fn claims_layer(mut req: axum::extract::Request) -> axum::extract::Request {
    let token = req.headers().get("authorization").and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "));
    if let Some(claims) = token.and_then(verify_token) {
        req.extensions_mut().insert(claims);
    }
    req
}
// ANCHOR_END: claims-layer

/// The claims of a token, or `None` for a token that nobody issued. Your own check goes here, such as the verification
/// of a JWT or a lookup of a session. These tests know three tokens: ann is one of the staff.
fn verify_token(token: &str) -> Option<Claims> {
    let roles = match token {
        "ann" => vec!["staff".to_owned()],
        "bob" | "mallory" => vec![],
        _ => return None,
    };
    Some(Claims { sub: token.to_owned(), roles })
}

fn with_claims() -> axum::Router {
    api::Server::new(Gated).into_router().layer(tower::util::MapRequestLayer::new(claims_layer))
}

// ANCHOR: outer-errors
/// Layers outside the server that fail with an error, such as a timeout or a full queue. axum turns such an error
/// into a response with `HandleErrorLayer`. `errors()` renders it in the error schema of the description, so a
/// client decodes it as its typed error.
fn guarded(max_in_flight: usize) -> axum::Router {
    let server = api::Server::new(Shop::default());
    let errors = server.errors();
    server.into_router().layer(
        tower::ServiceBuilder::new()
            .layer(axum::error_handling::HandleErrorLayer::new(move |e: tower::BoxError| {
                let status = if e.is::<tower::timeout::error::Elapsed>() {
                    StatusCode::GATEWAY_TIMEOUT
                } else {
                    StatusCode::SERVICE_UNAVAILABLE
                };
                std::future::ready(errors.response(status, e.to_string()))
            }))
            .load_shed()
            .concurrency_limit(max_in_flight)
            .timeout(Duration::from_secs(30)),
    )
}
// ANCHOR_END: outer-errors

// ANCHOR: stack
/// Every kind of layer in one server. A request passes them top to bottom.
fn full_stack() -> axum::Router {
    api::Server::new(Gated)
        // Inside the server, after routing and the check of the credentials that the description asks for. Their
        // errors go out in the error schema.
        .operation_layer(tower::timeout::TimeoutLayer::new(Duration::from_secs(10)))
        // The alternative that passed is in the extensions already: this layer sees who sent the request.
        .operation_layer(tower::filter::FilterLayer::new(|req: api::Request| {
            let passed = req.extensions().get::<api::Passed<api::server::SchemeValue<Gated>>>();
            let mut keys = passed.into_iter().flat_map(|p| p.values.iter().cloned().filter_map(|v| v.bearer()));
            if keys.any(|key| key == "mallory") {
                return Err(api::ApiError::new(StatusCode::FORBIDDEN, &types::Error::new("blocked")));
            }
            Ok(req)
        }))
        .into_router()
        // Outside the server, on every request before routing. The last one added runs first.
        .layer(tower::util::MapRequestLayer::new(claims_layer))
        .layer(tower_http::cors::CorsLayer::permissive())
}
// ANCHOR_END: stack

async fn get(router: axum::Router, path: &str, bearer: Option<&str>) -> axum::http::Response<axum::body::Body> {
    let token = bearer.unwrap_or("secret");
    let req = axum::http::Request::get(path)
        .header("Authorization", format!("Bearer {token}"))
        .header("Origin", "https://shop.example.com");
    router.oneshot(req.body(axum::body::Body::empty()).unwrap()).await.unwrap()
}

async fn text(resp: axum::http::Response<axum::body::Body>) -> String {
    String::from_utf8(axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap()
}

#[tokio::test]
async fn the_web_app_and_its_api_share_one_port() {
    let products = get(web_app(), "/api/internal/v1/products", None).await;
    assert_eq!(products.status(), 200);
    assert_eq!(products.headers()["content-type"], "application/json");
    let unknown = get(web_app(), "/api/internal/v1/nothing-here", None).await;
    assert_eq!(unknown.status(), 404, "an unknown API path is the API's 404, not the app");
    assert!(text(unknown).await.starts_with("{\"message\":"));
    let script = get(web_app(), "/assets/app.js", None).await;
    assert_eq!(text(script).await, "console.log(\"shop\");\n");
    let deep_link = get(web_app(), "/products/7", None).await;
    assert_eq!(deep_link.status(), 200);
    assert!(text(deep_link).await.contains("<title>Shop</title>"), "the app's router handles the path");
}

#[tokio::test]
async fn claims_become_who_is_calling() {
    let ann = get(with_claims(), "/api/internal/v1/products", Some("ann")).await;
    assert_eq!(ann.status(), 200);
    assert_eq!(ann.headers()["x-next"], "ann");
    let anonymous = axum::http::Request::get("/api/internal/v1/products").body(axum::body::Body::empty()).unwrap();
    assert_eq!(with_claims().oneshot(anonymous).await.unwrap().status(), 401, "no claims, nobody");
    let forged = get(with_claims(), "/api/internal/v1/products", Some("forged")).await;
    assert_eq!(forged.status(), 401, "a token that verify_token refuses");
}

#[tokio::test]
async fn the_roles_of_the_claims_are_the_scopes() {
    let honey = types::Product::Jar(types::Jar::new(1, "Acacia honey".to_owned()));
    let create = |token: &str| {
        let req = axum::http::Request::post("/api/internal/v1/products")
            .header("Authorization", format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .body(axum::body::Body::from(serde_json::to_vec(&honey).unwrap()))
            .unwrap();
        with_claims().oneshot(req)
    };
    assert_eq!(create("bob").await.unwrap().status(), 403, "bob has no role");
    assert_eq!(create("ann").await.unwrap().status(), 501, "ann reaches the operation");
}

#[tokio::test]
async fn errors_of_outer_layers_go_out_in_the_error_schema() {
    assert_eq!(get(guarded(64), "/api/internal/v1/products", None).await.status(), 200);
    let full = get(guarded(0), "/api/internal/v1/products", None).await;
    assert_eq!(full.status(), 503);
    let body = text(full).await;
    assert!(body.starts_with("{\"message\":") && body.contains("overloaded"), "{body}");
}

#[tokio::test]
async fn the_full_stack_runs_in_order() {
    let ann = get(full_stack(), "/api/internal/v1/products", Some("ann")).await;
    assert_eq!(ann.status(), 200);
    assert_eq!(ann.headers()["access-control-allow-origin"], "*");
    assert_eq!(ann.headers()["x-next"], "ann");
    let mallory = get(full_stack(), "/api/internal/v1/products", Some("mallory")).await;
    assert_eq!(mallory.status(), 403, "the filter sees who sent the request");
    assert!(text(mallory).await.starts_with("{\"message\":"));
}

// ANCHOR: with-body
/// A `409` with a body of the catalog's own error type. A handler returns it as `Err(out_of_stock())`.
fn out_of_stock() -> api::ApiError {
    api::ApiError::new(StatusCode::CONFLICT, &types::Error::new("the product is out of stock"))
}
// ANCHOR_END: with-body

#[tokio::test]
async fn an_error_goes_out_with_its_own_body() {
    let refuse = tower::filter::FilterLayer::new(|_: api::Request| Err::<api::Request, _>(out_of_stock()));
    let resp =
        get(api::Server::new(Shop::default()).operation_layer(refuse).into_router(), "/api/internal/v1/products", None)
            .await;
    assert_eq!(resp.status(), 409);
    assert_eq!(resp.headers()["content-type"], "application/json");
    assert_eq!(text(resp).await, r#"{"message":"the product is out of stock"}"#);
}

// ANCHOR: proxy
/// Finds the address of the client behind your reverse proxies and attaches it as `honig::ClientAddr`. `trusted` are
/// the addresses of your proxies. The header counts only on a connection from one of them. The client is the last hop
/// of `X-Forwarded-For` that is no proxy of yours: every hop before it is text that the client itself may have sent.
fn client_addr(trusted: &[IpAddr], mut req: axum::extract::Request) -> axum::extract::Request {
    let connection = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|info| info.0.ip());
    if connection.is_some_and(|proxy| trusted.contains(&proxy)) {
        let forwarded = req.headers().get_all("x-forwarded-for").iter().filter_map(|value| value.to_str().ok());
        let mut hops = forwarded.flat_map(|value| value.split(',')).filter_map(|hop| hop.trim().parse::<IpAddr>().ok());
        if let Some(client) = hops.rfind(|hop| !trusted.contains(hop)) {
            // The header has no port.
            req.extensions_mut().insert(honig::ClientAddr(SocketAddr::new(client, 0)));
        }
    }
    req
}

/// The API behind the proxy at `proxy`. `into_make_service_with_connect_info` gives each request the address of its
/// connection.
async fn serve_behind(listener: tokio::net::TcpListener, proxy: IpAddr) -> std::io::Result<()> {
    let app = api::Server::new(Shop::default())
        .into_router()
        .layer(tower::util::MapRequestLayer::new(move |req| client_addr(&[proxy], req)));
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await
}
// ANCHOR_END: proxy

#[test]
fn the_client_is_the_last_hop_that_is_no_proxy() {
    let proxy: IpAddr = [10, 0, 0, 1].into();
    let request = |from: [u8; 4], forwarded: &str| {
        let mut req = axum::http::Request::get("/api/internal/v1/products")
            .header("x-forwarded-for", forwarded)
            .body(axum::body::Body::empty())
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from((from, 4000))));
        honig::peer(client_addr(&[proxy], req).extensions()).map(|addr| addr.ip().to_string())
    };
    // The first hop is what the client claimed. The proxy appended the address that it saw.
    assert_eq!(request([10, 0, 0, 1], "1.2.3.4, 203.0.113.7").as_deref(), Some("203.0.113.7"));
    assert_eq!(request([10, 0, 0, 1], "203.0.113.7, 10.0.0.1").as_deref(), Some("203.0.113.7"));
    // A connection that does not come from the proxy: its header counts for nothing.
    assert_eq!(request([198, 51, 100, 9], "1.2.3.4").as_deref(), Some("198.51.100.9"));
}

#[tokio::test]
async fn the_server_behind_a_proxy_answers() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api/internal/v1/products", listener.local_addr().unwrap());
    tokio::spawn(serve_behind(listener, [127, 0, 0, 1].into()));
    let answer = reqwest::Client::new().get(url).header("Authorization", "Bearer secret").send().await.unwrap();
    assert_eq!(answer.status(), 200);
}

// ANCHOR: operate
/// The API with a health route that the description does not declare. When `stop` resolves the server accepts no new
/// connection and lets the open requests finish.
async fn serve(
    listener: tokio::net::TcpListener,
    stop: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let app = api::Server::new(Shop::default()).into_router().route("/healthz", axum::routing::get(|| async { "ok" }));
    axum::serve(listener, app).with_graceful_shutdown(stop).await
}
// ANCHOR_END: operate

#[tokio::test]
async fn the_server_answers_its_health_route_and_stops_when_told() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/healthz", listener.local_addr().unwrap());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(serve(listener, async {
        stopped.await.ok();
    }));
    assert_eq!(reqwest::get(url).await.unwrap().text().await.unwrap(), "ok", "no API key: the route is not of the API");
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
}

// ANCHOR: default-status
/// The `default` response of `createProduct` with the status `409`. `DefaultStatus` has no `Created` and no
/// `Forbidden`, because the operation declares `201` and `403` as responses of their own.
fn duplicate_sku() -> ops::create_product::Response {
    ops::create_product::Response::Default {
        status: ops::create_product::DefaultStatus::Conflict,
        body: types::Error::new("a product has this SKU already"),
    }
}
// ANCHOR_END: default-status

#[test]
fn a_default_response_says_its_status() {
    let ops::create_product::Response::Default { status, .. } = duplicate_sku() else { panic!("not the default") };
    assert_eq!(status.as_u16(), 409);
}

// ANCHOR: own-error
/// The stock of a product from the report of the warehouse. A report that is no number is a `500`. The client gets a
/// fixed message, because the message of an `ApiError` goes out in the error body. The cause goes to the log.
fn stock(report: &str) -> Result<u32, api::ApiError> {
    report.trim().parse().map_err(|cause: std::num::ParseIntError| {
        tracing::error!(%cause, "the report of the warehouse is no number");
        api::ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, &types::Error::new("the stock is unavailable"))
    })
}
// ANCHOR_END: own-error

#[test]
fn a_failure_of_the_server_keeps_its_cause_from_the_client() {
    assert_eq!(stock(" 12\n"), Ok(12));
    let refused = stock("twelve").unwrap_err();
    assert_eq!(refused.to_string(), r#"500: {"message":"the stock is unavailable"}"#);
}

// ANCHOR: storage
/// A product as the database stores it: plain columns that know nothing of the API.
pub struct ProductRow {
    pub id: i64,
    pub name: String,
    pub sku: Option<String>,
}

/// The row as the API's product. `Jar` takes a checked SKU, so the parsing cannot be left out. A stored SKU
/// that the pattern of the API refuses is an `Err` here, and `?` in a handler answers `500`.
impl TryFrom<ProductRow> for types::Jar {
    type Error = honig::BuildError;

    fn try_from(row: ProductRow) -> Result<Self, Self::Error> {
        let sku = row.sku.map(types::JarSku::try_from).transpose()?;
        Ok(Self { sku, ..Self::new(row.id, row.name) })
    }
}

/// The product of the API as a row. A checked value is valid text.
impl From<types::Jar> for ProductRow {
    fn from(product: types::Jar) -> Self {
        Self { id: product.id, name: product.name, sku: product.sku.map(String::from) }
    }
}
// ANCHOR_END: storage

#[test]
fn a_row_converts_at_the_seam() {
    let row = ProductRow { id: 7, name: "Acacia honey".to_owned(), sku: Some("ACA-0042".to_owned()) };
    let honey: types::Jar = row.try_into().unwrap();
    assert_eq!(ProductRow::from(honey).sku.as_deref(), Some("ACA-0042"));
    let stale =
        types::Jar::try_from(ProductRow { id: 7, name: "Acacia honey".to_owned(), sku: Some("ACA-42".to_owned()) });
    assert_eq!(api::ApiError::from(stale.unwrap_err()).status, 500, "stored data that the API refuses");
}
