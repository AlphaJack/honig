//! Recipes: whole setups that combine the pieces of the other pages.

use honig::http::StatusCode;

use shop::api::internal::{self as api, operations as ops, types};
use tower::ServiceExt;

use super::Shop;
use super::auth::{Claims, Gated};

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

fn behind_claims() -> axum::Router {
    api::Server::new(Gated).into_router().layer(tower::util::MapRequestLayer::new(claims_layer))
}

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
async fn claims_become_who_is_calling() {
    let ann = get(behind_claims(), "/api/internal/v1/products", Some("ann")).await;
    assert_eq!(ann.status(), 200);
    assert_eq!(ann.headers()["x-next"], "ann");
    let anonymous = axum::http::Request::get("/api/internal/v1/products").body(axum::body::Body::empty()).unwrap();
    assert_eq!(behind_claims().oneshot(anonymous).await.unwrap().status(), 401, "no claims, nobody");
    let forged = get(behind_claims(), "/api/internal/v1/products", Some("forged")).await;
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
        behind_claims().oneshot(req)
    };
    assert_eq!(create("bob").await.unwrap().status(), 403, "bob has no role");
    assert_eq!(create("ann").await.unwrap().status(), 501, "ann reaches the operation");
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
