//! How much memory the future of one request takes: `ApiService::call` boxes it, so each request copies it into the
//! heap once.

use e2e::v32_download::api::{self, ApiError, operations};
use tower::Service as _;

struct Exports;

fn unused<T>() -> Result<T, ApiError> {
    Err(ApiError::from(api::Problem::new(http::StatusCode::INTERNAL_SERVER_ERROR, "not called")))
}

impl api::Api for Exports {
    async fn get_export(
        &self,
        _: operations::get_export::Request,
    ) -> Result<operations::get_export::Response, ApiError> {
        unused()
    }
    async fn get_manifest(
        &self,
        _: operations::get_manifest::Request,
    ) -> Result<operations::get_manifest::Response, ApiError> {
        unused()
    }
    async fn replace_manifest(
        &self,
        _: operations::replace_manifest::Request,
    ) -> Result<operations::replace_manifest::Response, ApiError> {
        unused()
    }
    async fn count_sections(
        &self,
        _: operations::count_sections::Request,
    ) -> Result<operations::count_sections::Response, ApiError> {
        Ok(operations::count_sections::Response::NoContent)
    }
    async fn get_thumbnail(
        &self,
        _: operations::get_thumbnail::Request,
    ) -> Result<operations::get_thumbnail::Response, ApiError> {
        unused()
    }
}

#[test]
fn the_future_of_a_request_stays_small() {
    let mut service = api::Server::new(Exports).into_service();
    let request = http::Request::get("/exports/x/sections?names=a")
        .header(http::header::HOST, "shop.example.com")
        .body(http_body_util::Empty::<bytes::Bytes>::new())
        .unwrap();
    let served = service.call(request);
    let size = size_of_val(&*served);
    assert!(size <= 1260, "{size} bytes");
}
