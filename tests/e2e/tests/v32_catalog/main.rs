//! The recipes of the book on the catalog of `examples/shop`. Each module is a page. The book includes its anchors.

#![cfg(feature = "axum")]

#[path = "../support/mod.rs"]
mod support;
#[path = "../support/wide_events.rs"]
mod wide_events;

mod adapters;
#[macro_use]
mod auth;
mod client;
mod errors;
mod lambda;
mod layers;
mod observability;
mod recipes;
mod schemas;
mod uploads;
mod webhooks;
mod websocket;

use shop::Catalog;
use shop::api::{self, operations as ops, types};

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
