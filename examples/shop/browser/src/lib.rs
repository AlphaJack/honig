//! The client of the shop's public API in a browser. `GlooTransport` sends through `fetch` and exists on
//! `wasm32-unknown-unknown` only, so the crate is empty on any other target.
#![cfg(target_arch = "wasm32")]

use honig::browser::GlooTransport;

pub mod api;

// ANCHOR: cookie-from-transport
/// A client of the shop in the browser. The browser sends the `session` cookie by itself, so the client sends no
/// `Cookie` of its own. `csrf` is the token that the session gave at sign-in.
pub fn client(csrf: String) -> Result<api::Client, api::ClientError> {
    let client = api::Client::new("/api", GlooTransport::new())?;
    Ok(client.with_session_from_transport().with_csrf(csrf))
}
// ANCHOR_END: cookie-from-transport
