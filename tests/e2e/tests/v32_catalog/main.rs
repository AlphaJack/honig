//! The recipes of the book on the catalog of `examples/shop`. Each module is a page. The book includes its anchors.

#![cfg(feature = "axum")]

/// The verifiers and the operations of the staff tools and the warehouse, for a server of a test that serves the products only. Each
/// file that calls it has its own `not_here!`.
macro_rules! no_back_office {
    () => {
        type Staff = ();
        type Warehouse = ();

        async fn verify_staff(
            &self,
            _: &str,
            _: &api::Request,
        ) -> Result<Option<api::Granted<(), ops::StaffScope>>, api::ApiError> {
            Ok(None)
        }

        async fn verify_warehouse(&self, _: &api::Request) -> Result<Option<()>, api::ApiError> {
            Ok(None)
        }

        not_here!(import_products, put_label, report_stock);
    };
}

#[path = "../support/mod.rs"]
mod support;
#[path = "../support/wide_events.rs"]
mod wide_events;

mod adapters;
#[macro_use]
mod auth;
mod client;
mod compression;
mod cookies;
mod deploy;
mod errors;
mod jwt;
mod lambda;
mod layers;
mod observability;
mod recipes;
mod schemas;
mod split;
mod stub;
mod uploads;
mod uploads_early;
mod webhooks;
mod websocket;

use shop::Shop;
use shop::api::internal::{self as api, operations as ops, types};

/// Answers a request that the server refuses itself in the catalog's own error body, `Error {message}`. No standard
/// defines its field, so this fills it: the detail goes in `message`. A body that a handler or layer set itself goes
/// out as it is.
// ANCHOR: error_response
pub fn error_body(rejection: api::Rejection) -> api::Response {
    rejection.json(&types::Error { message: rejection.message() })
}
// ANCHOR_END: error_response

/// Acacia honey: the product every recipe creates.
fn honey() -> types::ProductRequest {
    types::ProductRequest::Jar(types::JarRequest::new("Acacia honey"))
}
