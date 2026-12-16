//! What the catalog's tests share: the error body of a refused request and the product they create.

use honig::http::StatusCode;
use honig::websocket::{CloseCode, CloseFrame};
use shop::api::internal::{self as api, types};

/// Answers a request that the server refuses itself in the catalog's own error body, `Error {message}`.
///
/// No standard defines its field, so this fills it: the detail goes in `message`. A body that a handler or layer set itself goes
/// out as it is.
// ANCHOR: error_response
pub(crate) fn error_body(rejection: &api::RejectedRequest) -> types::Error {
    types::Error::new(rejection.message())
}
// ANCHOR_END: error_response

/// Acacia honey: the product every test creates.
pub(crate) fn honey() -> types::ProductRequest {
    types::ProductRequest::Jar(types::JarRequest::new("Acacia honey"))
}

/// The live catalog of a test that opens no WebSocket.
pub(crate) struct NoLiveCatalog;

impl api::server::CatalogSocket for NoLiveCatalog {
    async fn look_up_product(&mut self, _: types::Lookup) -> Result<types::Found, CloseFrame> {
        Err(CloseFrame { code: CloseCode::INTERNAL, reason: "no live catalog".to_owned() })
    }
}

/// Refuses the handshake of the live catalog.
pub(crate) fn no_live_catalog() -> Result<NoLiveCatalog, api::ApiError> {
    Err(api::ApiError::new(StatusCode::NOT_IMPLEMENTED, &types::Error::new("no live catalog")))
}
