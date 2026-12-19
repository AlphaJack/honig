//! How many allocations a request with a scoped bearer token takes beside an open one on the same server. A global
//! allocator counts them. So the number is exact and the same on every machine. It is its own test binary because the
//! allocator is process-wide.

use bench_support::counting::{self, Counting};
use e2e::v32_scopes::api::{
    self,
    operations::{self as ops, BearerScope},
};
use honig::__private::new_request;
use honig::http::HeaderValue;
use subtle::ConstantTimeEq as _;

#[global_allocator]
static ALLOC: Counting = Counting;

/// The token that the shop issued.
const TOKEN: &str = "t0k3n";

/// Grants its token `orders:read`.
struct Shop;

impl api::Api for Shop {
    type Bearer = ();
    async fn verify_bearer(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<(), BearerScope>>, api::ApiError> {
        let issued = bool::from(token.as_bytes().ct_eq(TOKEN.as_bytes()));
        Ok(issued.then(|| api::Granted::new((), vec![BearerScope::OrdersRead])))
    }
    async fn list_orders(
        &self,
        req: ops::list_orders::Request<Self>,
    ) -> Result<ops::list_orders::Response, api::ApiError> {
        Ok(ops::list_orders::Response::Ok(req.params.lang.unwrap_or_default()))
    }
    async fn create_order(
        &self,
        req: ops::create_order::Request<Self>,
    ) -> Result<ops::create_order::Response, api::ApiError> {
        Ok(ops::create_order::Response::Ok(req.params.lang.unwrap_or_default()))
    }
    async fn list_refunds(
        &self,
        req: ops::list_refunds::Request<Self>,
    ) -> Result<ops::list_refunds::Response, api::ApiError> {
        Ok(ops::list_refunds::Response::Ok(req.params.lang.unwrap_or_default()))
    }
    async fn create_refund(
        &self,
        req: ops::create_refund::Request<Self>,
    ) -> Result<ops::create_refund::Response, api::ApiError> {
        Ok(ops::create_refund::Response::Ok(req.params.lang.unwrap_or_default()))
    }
    async fn open(&self, req: ops::open::Request) -> Result<ops::open::Response, api::ApiError> {
        Ok(ops::open::Response::Ok(req.params.lang.unwrap_or_default()))
    }
}

#[tokio::test]
async fn a_scoped_token_copies_its_credential_once() {
    let service = api::Server::new(Shop).into_service();
    // The allocations of one request to `path`, with a bearer token or none, after one to warm up.
    let allocations = async |path: &str, token: bool| {
        let request = || {
            let mut req = new_request("GET", path.to_owned(), vec![]).unwrap();
            if token {
                req.headers_mut().append("authorization", HeaderValue::from_static("Bearer t0k3n"));
            }
            req
        };
        assert_eq!(service.handle(request()).await.status().as_u16(), 200);
        let req = request();
        let mark = counting::start();
        let status = service.handle(req).await.status().as_u16();
        let (allocations, _) = mark.stop();
        assert_eq!(status, 200);
        allocations
    };
    let open = allocations("/public", false).await;
    let scoped = allocations("/orders", true).await;
    println!("open {open}, scoped {scoped}");
    // The token and the list that stores it, the future of `verify_bearer`, the scopes it grants and their names, and
    // the verdict of each scheme. The values of the alternative that passed are `()` here: their list allocates nothing.
    assert!(scoped - open <= 6, "a scoped token took {scoped} allocations, an open request {open}");
}
