//! What the catalog's tests share: the error body of a refused request and the product they create.

use shop::api::internal::{self as api, types};

/// Answers a request that the server refuses itself in the catalog's own error body, `Error {message}`.
///
/// No standard defines its field, so this fills it: the detail goes in `message`. A body that a handler or layer set itself goes
/// out as it is.
// ANCHOR: error_response
pub(crate) fn error_body(rejection: &api::RejectedRequest) -> api::Response {
    rejection.json(&types::Error { message: rejection.message() })
}
// ANCHOR_END: error_response

/// Acacia honey: the product every test creates.
pub(crate) fn honey() -> types::ProductRequest {
    types::ProductRequest::Jar(types::JarRequest::new("Acacia honey"))
}
