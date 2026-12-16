//! Whole setups that combine the pieces of the other pages.

use honig::http::StatusCode;
use honig::http::request::Parts;

use shop::api::internal::{self as api, operations as ops, types};
use tower::ServiceExt;

use super::Shop;
use super::auth::{Claims, Gated};

/// Your auth layer: it attaches the claims of a bearer token that `verify_token` accepts. A request without them goes
/// on, and the server answers it `401`.
fn claims_layer(mut req: axum::extract::Request) -> axum::extract::Request {
    let token = req.headers().get("authorization").and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "));
    if let Some(claims) = token.and_then(verify_token) {
        req.extensions_mut().insert(claims);
    }
    req
}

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
    let service = api::Server::new(Gated).into_service();
    axum::Router::new().fallback_service(service).layer(tower::util::MapRequestLayer::new(claims_layer))
}

async fn get(router: axum::Router, path: &str, bearer: Option<&str>) -> http::Response<axum::body::Body> {
    let token = bearer.unwrap_or("secret");
    let req = http::Request::get(path)
        .header("host", "localhost")
        .header("Authorization", format!("Bearer {token}"))
        .header("Origin", "https://shop.example.com");
    router.oneshot(req.body(axum::body::Body::empty()).unwrap()).await.unwrap()
}

async fn text(resp: http::Response<axum::body::Body>) -> String {
    String::from_utf8(axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap().to_vec()).unwrap()
}

#[tokio::test]
async fn claims_become_who_is_calling() {
    let ann = get(behind_claims(), "/api/internal/v1/products", Some("ann")).await;
    assert_eq!(ann.status(), 200);
    assert_eq!(ann.headers()["x-next"], "ann");
    let anonymous = http::Request::get("/api/internal/v1/products")
        .header("host", "localhost")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(behind_claims().oneshot(anonymous).await.unwrap().status(), 401, "no claims, nobody");
    let forged = get(behind_claims(), "/api/internal/v1/products", Some("forged")).await;
    assert_eq!(forged.status(), 401, "a token that verify_token refuses");
}

#[tokio::test]
async fn the_roles_of_the_claims_are_the_scopes() {
    let honey = types::Product::Jar(types::Jar::new(1, "Acacia honey".to_owned()));
    let create = |token: &str| {
        let req = http::Request::post("/api/internal/v1/products")
            .header("host", "localhost")
            .header("Authorization", format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .body(axum::body::Body::from(serde_json::to_vec(&honey).unwrap()))
            .unwrap();
        behind_claims().oneshot(req)
    };
    assert_eq!(create("bob").await.unwrap().status(), 403, "bob has no role");
    assert_eq!(create("ann").await.unwrap().status(), 501, "ann reaches the operation");
}

/// A `409` with a body of the catalog's own error type. A handler returns it as `Err(out_of_stock())`.
fn out_of_stock() -> api::ApiError {
    api::ApiError::new(StatusCode::CONFLICT, &types::Error::new("the product is out of stock"))
}

#[tokio::test]
async fn an_error_goes_out_with_its_own_body() {
    let refuse = tower::filter::FilterLayer::new(|_: api::OperationRequest<Shop>| {
        Err::<api::OperationRequest<Shop>, _>(out_of_stock())
    });
    let service = api::Server::new(Shop::default()).operation_layer(refuse).into_service();
    let router = axum::Router::new().fallback_service(service);
    let resp = get(router, "/api/internal/v1/products", None).await;
    assert_eq!(resp.status(), 409);
    assert_eq!(resp.headers()["content-type"], "application/json");
    assert_eq!(text(resp).await, r#"{"message":"the product is out of stock"}"#);
}

/// The `default` response of `createProduct` with the status `409`. `DefaultStatus` has no `Created` and no
/// `Forbidden`, because the operation declares `201` and `403` as responses of their own.
fn duplicate_sku() -> ops::create_product::Response {
    ops::create_product::Response::Default {
        status: ops::create_product::DefaultStatus::CONFLICT,
        body: types::Error::new("a product has this SKU already"),
    }
}

#[test]
fn a_default_response_says_its_status() {
    let ops::create_product::Response::Default { status, .. } = duplicate_sku() else { panic!("not the default") };
    assert_eq!(status.as_u16(), 409);
}

/// A catalog that stores each product as JSON text. A stored row that no longer decodes is a `500`.
struct OnDisk;

impl api::Api for OnDisk {
    async fn get_product(
        &self,
        req: ops::get_product::Request<Self>,
    ) -> Result<ops::get_product::Response, api::ApiError> {
        let row = format!(r#"{{"id": {}, "name": "#, req.params.product_id);
        let jar: types::Jar = serde_json::from_str(&row)?;
        Ok(ops::get_product::Response::Ok(jar.into()))
    }

    type Bearer = ();

    type CatalogSocket = super::shared::NoLiveCatalog;

    async fn catalog_socket(
        &self,
        _: &Parts,
        (): ops::catalog_socket::Security<Self>,
    ) -> Result<super::shared::NoLiveCatalog, api::ApiError> {
        super::shared::no_live_catalog()
    }

    fn error_response(rejection: &api::RejectedRequest) -> types::Error {
        super::shared::error_body(rejection)
    }

    async fn verify_bearer(
        &self,
        _: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<(), ops::BearerScope>>, api::ApiError> {
        Ok(Some(().into()))
    }

    not_here!(
        list_products,
        create_product,
        export_products,
        create_export,
        delete_product,
        get_product_photo,
        put_product_photo;
        stream_product_events
    );
    no_back_office!();
}

#[tokio::test]
async fn an_error_of_your_own_code_is_a_500_without_its_message() {
    let router = axum::Router::new().fallback_service(api::Server::new(OnDisk).into_service());
    let resp = get(router, "/api/internal/v1/products/7", None).await;
    assert_eq!(resp.status(), 500);
    let body = text(resp).await;
    assert!(body.contains("internal error") && !body.contains("EOF"), "{body}");
}
