//! Who sent the request. `verify_api_key` finds them from the key or from what outer layers attached.

use honig::http::StatusCode;
use sha2::Digest as _;
use std::collections::BTreeMap;
use std::net::SocketAddr;

use shop::api::{self, operations as ops, types};
use tower::ServiceExt;

/// The operations that a server of this file does not serve.
macro_rules! not_here {
    ($($operation:ident),*) => {$(
        async fn $operation(
            &self,
            _: ops::$operation::Params,
            _: ops::$operation::Security<Self>,
            _: &api::Context<'_>,
        ) -> ops::$operation::Result {
            Err(api::ApiError::new(StatusCode::NOT_IMPLEMENTED, "not here"))
        }
    )*};
}

/// What an authentication layer in front of the router attached.
#[derive(Clone)]
struct User(&'static str);

/// Finds the user with its function: from the key, or from what a layer in front of the router attached.
pub(super) struct Server(pub(super) fn(&str, &api::Request) -> Option<String>);

/// The user that a layer in front of the router authenticated, with the address of the client.
fn user_from_layer(_: &str, req: &api::Request) -> Option<String> {
    let user = req.extensions().get::<User>()?;
    let address = honig::peer(req.extensions())?;
    Some(format!("{} from {address}", user.0))
}

impl api::Api for Server {
    fn error_response(rejection: api::Rejection) -> api::Response {
        super::error_body(rejection)
    }
    type ApiKey = String;

    /// Who sent the request, as the function of the server finds it, with no role. 401 for nobody.
    async fn verify_api_key(
        &self,
        key: &str,
        req: &api::Request,
    ) -> Result<Option<api::Granted<String, ops::ApiKeyScope>>, api::ApiError> {
        Ok((self.0)(key, req).map(|value| api::Granted { value, scopes: vec![] }))
    }

    async fn list_products(
        &self,
        _: ops::list_products::Params,
        security: ops::list_products::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::list_products::Result {
        let ops::list_products::Security::ApiKey(who) = &security;
        Ok(ops::list_products::Response::Ok { body: vec![], x_next: Some(who.clone()) })
    }
    not_here!(
        create_product,
        get_product,
        export_products,
        delete_product,
        get_product_photo,
        put_product_photo,
        stream_product_events
    );
}

// ANCHOR: claims
/// What the auth layer that you already run puts in the extensions of a request that it accepted.
#[derive(Clone)]
pub struct Claims {
    pub sub: String,
}
// ANCHOR_END: claims

/// A catalog behind an auth layer.
pub(super) struct Gated;

impl api::Api for Gated {
    fn error_response(rejection: api::Rejection) -> api::Response {
        super::error_body(rejection)
    }

    // ANCHOR: claims-verify
    type ApiKey = String;

    /// The layer in front already checked the request, so the key is not checked again. The subject of the claims is
    /// who sent the request, with no role. A request without claims gets `401`.
    async fn verify_api_key(
        &self,
        _: &str,
        req: &api::Request,
    ) -> Result<Option<api::Granted<String, ops::ApiKeyScope>>, api::ApiError> {
        Ok(req.extensions().get::<Claims>().map(|claims| api::Granted { value: claims.sub.clone(), scopes: vec![] }))
    }
    // ANCHOR_END: claims-verify

    async fn list_products(
        &self,
        _: ops::list_products::Params,
        security: ops::list_products::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::list_products::Result {
        let ops::list_products::Security::ApiKey(who) = &security;
        Ok(ops::list_products::Response::Ok { body: vec![], x_next: Some(who.clone()) })
    }
    not_here!(
        create_product,
        get_product,
        export_products,
        delete_product,
        get_product_photo,
        put_product_photo,
        stream_product_events
    );
}

fn serve() -> axum::Router {
    api::Server::new(Server(user_from_layer)).into_router()
}

fn list(router: axum::Router) -> axum::http::Response<axum::body::Body> {
    let req =
        axum::http::Request::get("/v1/products").header("X-API-Key", "k").body(axum::body::Body::empty()).unwrap();
    honig::block_on(router.oneshot(req)).unwrap()
}

#[test]
fn layer_values_and_connect_info_reach_the_operation_layers() {
    let peer: SocketAddr = "192.0.2.7:4100".parse().unwrap();
    let router = serve()
        .layer(axum::Extension(User("ann")))
        // What `into_make_service_with_connect_info` attaches.
        .layer(axum::Extension(axum::extract::ConnectInfo(peer)));
    let resp = list(router);
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers()["x-next"], "ann from 192.0.2.7:4100");
}

#[test]
fn without_the_layer_authentication_refuses() {
    assert_eq!(list(serve()).status(), 401);
}

// ANCHOR: sellers
/// A shop of several sellers. Each seller has an API key and products of its own.
struct Sellers {
    /// The seller that each API key belongs to, by the SHA-256 of the key. The shop stores no key.
    keys: BTreeMap<[u8; 32], String>,
    /// The products of each seller.
    products: BTreeMap<String, Vec<types::Product>>,
}

/// The SHA-256 of an API key. A lookup by it tells nothing about a stored key through its duration.
fn digest(key: &str) -> [u8; 32] {
    sha2::Sha256::digest(key).into()
}
// ANCHOR_END: sellers

impl api::Api for Sellers {
    fn error_response(rejection: api::Rejection) -> api::Response {
        super::error_body(rejection)
    }

    // ANCHOR: credentials
    type ApiKey = String;

    /// The seller that the key belongs to, with no role. `None` for a key that nobody has: the server answers 401.
    async fn verify_api_key(
        &self,
        key: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<String, ops::ApiKeyScope>>, api::ApiError> {
        Ok(self.keys.get(&digest(key)).map(|seller| api::Granted { value: seller.clone(), scopes: vec![] }))
    }
    // ANCHOR_END: credentials

    // ANCHOR: per-user
    /// The products of the seller who sent the request, and of no other seller.
    async fn list_products(
        &self,
        _: ops::list_products::Params,
        security: ops::list_products::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::list_products::Result {
        let ops::list_products::Security::ApiKey(seller) = &security;
        let body = self.products.get(seller).cloned().unwrap_or_default();
        Ok(ops::list_products::Response::Ok { body, x_next: None })
    }
    // ANCHOR_END: per-user

    not_here!(
        create_product,
        get_product,
        export_products,
        delete_product,
        get_product_photo,
        put_product_photo,
        stream_product_events
    );
}

/// A product with this ID and name.
fn product(id: i64, name: &str) -> types::Product {
    types::Product::Jar(types::Jar::new(id, name.to_owned()))
}

/// Ann sells acacia honey and Bob chestnut honey.
fn sellers() -> axum::Router {
    let products =
        [("ann".to_owned(), vec![product(0, "Acacia honey")]), ("bob".to_owned(), vec![product(1, "Chestnut honey")])];
    let keys = [(digest("key-of-ann"), "ann".to_owned()), (digest("key-of-bob"), "bob".to_owned())];
    let shop = Sellers { keys: keys.into(), products: products.into() };
    api::Server::new(shop).into_router()
}

/// The status and the products that `GET /v1/products` answers to this key.
fn list_with_key(key: &str) -> (u16, Vec<types::Product>) {
    let req =
        axum::http::Request::get("/v1/products").header("X-API-Key", key).body(axum::body::Body::empty()).unwrap();
    let resp = honig::block_on(sellers().oneshot(req)).unwrap();
    let status = resp.status().as_u16();
    let body = honig::block_on(axum::body::to_bytes(resp.into_body(), usize::MAX)).unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

#[test]
fn a_seller_lists_only_its_own_products() {
    assert_eq!(list_with_key("key-of-ann"), (200, vec![product(0, "Acacia honey")]));
    assert_eq!(list_with_key("key-of-bob"), (200, vec![product(1, "Chestnut honey")]));
}

#[test]
fn an_unknown_key_is_refused() {
    assert_eq!(list_with_key("guess").0, 401);
}

/// The `Debug` of a client, as a log line shows it, holds its transport and none of its credentials.
#[test]
fn a_client_debug_hides_its_credentials() {
    let client = api::Client::new("no transport").with_api_key("key-secret");
    let shown = format!("{client:?}");
    assert!(!shown.contains("key-secret") && shown.contains("no transport"), "{shown}");
}
