//! How much memory the future of one request takes: `ApiService::call` boxes it, so each request copies it into the
//! heap once.

use e2e::v32_download::api::{self, ApiError, Blob, operations};
use tower::Service as _;

/// The one export, at `/exports/x`, which has no thumbnail.
struct Exports;

/// The ID of the one export.
const EXPORT: &str = "x";

/// The sections of the export.
const SECTIONS: [&str; 2] = ["a", "b"];

impl api::Api for Exports {
    async fn get_export(
        &self,
        req: operations::get_export::Request,
    ) -> Result<operations::get_export::Response, ApiError> {
        if req.params.id != EXPORT {
            return Ok(operations::get_export::Response::NotFound);
        }
        Ok(operations::get_export::Response::Ok(Blob::from(SECTIONS.join("\n").into_bytes())))
    }
    async fn get_manifest(
        &self,
        req: operations::get_manifest::Request,
    ) -> Result<operations::get_manifest::Response, ApiError> {
        if req.params.id != EXPORT {
            return Ok(operations::get_manifest::Response::NotFound);
        }
        let body = SECTIONS.map(str::to_owned).to_vec();
        Ok(operations::get_manifest::Response::Ok { body, etag: None, last_modified: None })
    }
    async fn replace_manifest(
        &self,
        req: operations::replace_manifest::Request,
    ) -> Result<operations::replace_manifest::Response, ApiError> {
        if req.params.id != EXPORT || req.params.body != SECTIONS {
            return Ok(operations::replace_manifest::Response::PreconditionFailed);
        }
        Ok(operations::replace_manifest::Response::NoContent)
    }
    async fn count_sections(
        &self,
        req: operations::count_sections::Request,
    ) -> Result<operations::count_sections::Response, ApiError> {
        if req.params.id != EXPORT || !req.params.names.iter().all(|name| SECTIONS.contains(&name.as_str())) {
            return Err(ApiError::from(api::Problem::new(http::StatusCode::NOT_FOUND, "no such section")));
        }
        Ok(operations::count_sections::Response::NoContent)
    }
    async fn get_thumbnail(
        &self,
        req: operations::get_thumbnail::Request,
    ) -> Result<operations::get_thumbnail::Response, ApiError> {
        let missing = format!("export {} has no thumbnail", req.params.id);
        Err(ApiError::from(api::Problem::new(http::StatusCode::NOT_FOUND, &missing)))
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
