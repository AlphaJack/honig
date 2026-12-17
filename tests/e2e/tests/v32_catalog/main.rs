//! The catalog of `examples/shop` behind tower and tower-http layers. The book includes some of their anchors.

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

        not_here!(import_products, put_label, report_stock, answer_question);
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
mod errors;
mod lambda;
mod layers;
mod observability;
mod schemas;
mod secrets;
mod setups;
mod shared;
mod split;
mod stub;
mod uploads;
mod uploads_early;
mod webhooks;

use shop::Shop;
use shop::api::internal::{self as api, operations as ops, types};
