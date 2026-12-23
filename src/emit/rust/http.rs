//! `operations.rs`, `client.rs`, `server.rs` and `tests.rs` built
//! as syntax trees.
//!
//! Generated code must stay clean under strict clippy and rustdoc lint sets. Its only `allow`s are the ones of
//! `syntax::file_allow` and a few on single items, each with its reason. So there are no unused bindings or imports.
//! Owned values are moved and not cloned. Large variants are boxed.

mod client;
mod codec;
mod examples;
mod method_names;
mod operations;
mod paths;
#[cfg(feature = "scaffold")]
pub(crate) mod scaffold;
mod security;
mod server;
mod shared;

pub(super) use client::{client, keeps_credentials, oauth_module};
pub(super) use examples::tests;
pub(super) use method_names::{number_operations, own_names};
pub(super) use operations::operations;
pub(super) use server::{api_handler, sends_problem, server, server_trait, unset_error_headers};
pub(super) use shared::{has_hooks, is_path, listed};
