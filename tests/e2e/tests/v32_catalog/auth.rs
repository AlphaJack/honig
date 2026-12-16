//! Who sent the request. `verify_bearer` finds them from the token or from what outer layers attached.

use honig::ReqwestTransport;
use honig::http::StatusCode;
use honig::http::request::Parts;
use sha2::Digest as _;
use std::collections::BTreeMap;
use std::net::SocketAddr;

use shop::api::internal::{self as api, operations as ops, types};
use tower::ServiceExt;

/// The operations that a server of this file does not serve. Those after `;` take no parameters.
macro_rules! not_here {
    ($($operation:ident),*; $($bare:ident),*) => {
        not_here!($($operation),*);
        $(
            async fn $bare(
                &self,
                _: ops::$bare::Request<Self>,
            ) -> Result<ops::$bare::Response, api::ApiError> {
                Err(api::ApiError::new(StatusCode::NOT_IMPLEMENTED, &api::types::Error::new("not here")))
            }
        )*
    };
    ($($operation:ident),*) => {$(
        async fn $operation(
            &self,
            _: ops::$operation::Request<Self>,
        ) -> Result<ops::$operation::Response, api::ApiError> {
            Err(api::ApiError::new(StatusCode::NOT_IMPLEMENTED, &api::types::Error::new("not here")))
        }
    )*};
}

/// What an authentication layer in front of the router attached.
#[derive(Clone)]
struct User(&'static str);

/// Finds the user with its function: from the token, or from what a layer in front of the router attached.
pub(super) struct Server(pub(super) fn(&str, &api::Request) -> Option<String>);

/// The user that a layer in front of the router authenticated, with the address of the client.
fn user_from_layer(_: &str, req: &api::Request) -> Option<String> {
    let user = req.extensions().get::<User>()?;
    let address = honig::client_addr(req)?;
    Some(format!("{} from {address}", user.0))
}

impl api::Api for Server {
    fn error_response(rejection: &api::RejectedRequest) -> types::Error {
        super::shared::error_body(rejection)
    }
    type Bearer = String;

    type CatalogSocket = super::shared::NoLiveCatalog;

    async fn catalog_socket(
        &self,
        _: &Parts,
        _: ops::catalog_socket::Security<Self>,
    ) -> Result<super::shared::NoLiveCatalog, api::ApiError> {
        super::shared::no_live_catalog()
    }

    /// Who sent the request, as the function of the server finds it, with no role. 401 for nobody.
    async fn verify_bearer(
        &self,
        key: &str,
        req: &api::Request,
    ) -> Result<Option<api::Granted<String, ops::BearerScope>>, api::ApiError> {
        Ok((self.0)(key, req).map(Into::into))
    }

    async fn list_products(
        &self,
        req: ops::list_products::Request<Self>,
    ) -> Result<ops::list_products::Response, api::ApiError> {
        Ok(ops::list_products::Response::Ok { body: vec![], x_next: Some(req.security) })
    }
    not_here!(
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

/// What the auth layer that you already run puts in the extensions of a request that it accepted.
#[derive(Clone)]
pub(crate) struct Claims {
    pub sub: String,
    pub roles: Vec<String>,
}

/// A catalog behind an auth layer.
pub(super) struct Gated;

impl api::Api for Gated {
    fn error_response(rejection: &api::RejectedRequest) -> types::Error {
        super::shared::error_body(rejection)
    }

    type Bearer = String;

    type CatalogSocket = super::shared::NoLiveCatalog;

    async fn catalog_socket(
        &self,
        _: &Parts,
        _: ops::catalog_socket::Security<Self>,
    ) -> Result<super::shared::NoLiveCatalog, api::ApiError> {
        super::shared::no_live_catalog()
    }

    /// The layer in front already checked the request, so the token is not checked again. The subject of the claims is
    /// who sent the request, and the roles that the description knows are its scopes. A request without claims gets
    /// `401`.
    async fn verify_bearer(
        &self,
        _: &str,
        req: &api::Request,
    ) -> Result<Option<api::Granted<String, ops::BearerScope>>, api::ApiError> {
        Ok(req.extensions().get::<Claims>().map(|claims| {
            api::Granted::new(
                claims.sub.clone(),
                claims.roles.iter().filter_map(|role| ops::BearerScope::from_name(role)).collect(),
            )
        }))
    }

    async fn list_products(
        &self,
        req: ops::list_products::Request<Self>,
    ) -> Result<ops::list_products::Response, api::ApiError> {
        Ok(ops::list_products::Response::Ok { body: vec![], x_next: Some(req.security) })
    }
    not_here!(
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

fn serve() -> axum::Router {
    let service = api::Server::new(Server(user_from_layer)).into_service();
    axum::Router::new().fallback_service(service)
}

async fn list(router: axum::Router) -> http::Response<axum::body::Body> {
    let req = http::Request::get("/api/internal/v1/products")
        .header("host", "localhost")
        .header("Authorization", "Bearer k")
        .body(axum::body::Body::empty())
        .unwrap();
    router.oneshot(req).await.unwrap()
}

#[tokio::test]
async fn layer_values_and_connect_info_reach_the_operation_layers() {
    let peer: SocketAddr = "192.0.2.7:4100".parse().unwrap();
    let router = serve()
        .layer(axum::Extension(User("ann")))
        // What `into_make_service_with_connect_info` attaches.
        .layer(axum::Extension(axum::extract::ConnectInfo(peer)));
    let resp = list(router).await;
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers()["x-next"], "ann from 192.0.2.7:4100");
}

#[tokio::test]
async fn without_the_layer_authentication_refuses() {
    assert_eq!(list(serve()).await.status(), 401);
}

/// A shop of several accounts. Each account has a token and products of its own.
struct Accounts {
    /// The account that each token belongs to, by the SHA-256 of the token. The shop stores no token.
    tokens: BTreeMap<[u8; 32], String>,
    /// The products of each account.
    products: BTreeMap<String, Vec<types::Product>>,
}

/// The SHA-256 of a token. A lookup by it tells nothing about a stored token through its duration.
fn digest(key: &str) -> [u8; 32] {
    sha2::Sha256::digest(key).into()
}

impl api::Api for Accounts {
    fn error_response(rejection: &api::RejectedRequest) -> types::Error {
        super::shared::error_body(rejection)
    }

    type Bearer = String;

    type CatalogSocket = super::shared::NoLiveCatalog;

    async fn catalog_socket(
        &self,
        _: &Parts,
        _: ops::catalog_socket::Security<Self>,
    ) -> Result<super::shared::NoLiveCatalog, api::ApiError> {
        super::shared::no_live_catalog()
    }

    /// The account that the token belongs to, with no role. `None` for a token that nobody has: the server answers 401.
    async fn verify_bearer(
        &self,
        key: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<String, ops::BearerScope>>, api::ApiError> {
        Ok(self.tokens.get(&digest(key)).map(|account| account.clone().into()))
    }

    /// The products of the account who sent the request, and of no other account.
    async fn list_products(
        &self,
        req: ops::list_products::Request<Self>,
    ) -> Result<ops::list_products::Response, api::ApiError> {
        let body = self.products.get(&req.security).cloned().unwrap_or_default();
        Ok(ops::list_products::Response::Ok { body, x_next: None })
    }

    not_here!(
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

/// A product with this ID and name.
fn product(id: i64, name: &str) -> types::Product {
    types::Product::Jar(types::Jar::new(id, name.to_owned()))
}

/// Ann has acacia honey and Bob chestnut honey.
fn accounts() -> axum::Router {
    let products =
        [("ann".to_owned(), vec![product(0, "Acacia honey")]), ("bob".to_owned(), vec![product(1, "Chestnut honey")])];
    let tokens = [(digest("token-of-ann"), "ann".to_owned()), (digest("token-of-bob"), "bob".to_owned())];
    let shop = Accounts { tokens: tokens.into(), products: products.into() };
    let service = api::Server::new(shop).into_service();
    axum::Router::new().fallback_service(service)
}

/// The status and the products that `GET /api/internal/v1/products` answers to this token.
async fn list_with_token(token: &str) -> (u16, Vec<types::Product>) {
    let req = http::Request::get("/api/internal/v1/products")
        .header("host", "localhost")
        .header("Authorization", format!("Bearer {token}"))
        .body(axum::body::Body::empty())
        .unwrap();
    let resp = accounts().oneshot(req).await.unwrap();
    let status = resp.status().as_u16();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

#[tokio::test]
async fn an_account_lists_only_its_own_products() {
    assert_eq!(list_with_token("token-of-ann").await, (200, vec![product(0, "Acacia honey")]));
    assert_eq!(list_with_token("token-of-bob").await, (200, vec![product(1, "Chestnut honey")]));
}

#[tokio::test]
async fn an_unknown_token_is_refused() {
    assert_eq!(list_with_token("guess").await.0, 401);
}

/// The `Debug` of a client, as a log line shows it, holds its transport and none of its credentials.
#[test]
fn a_client_debug_hides_its_credentials() {
    let client = api::Client::new("http://127.0.0.1:9", ReqwestTransport::new()).unwrap().with_bearer("key-secret");
    let shown = format!("{client:?}");
    assert!(!shown.contains("key-secret") && shown.contains("ReqwestTransport"), "{shown}");
}
