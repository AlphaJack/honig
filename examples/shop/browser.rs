//! The public API from a browser. No module declares this file and nothing builds it: `GlooTransport` compiles for
//! `wasm32-unknown-unknown` only. The book shows it as it is.

use shop::api::public as api;

// ANCHOR: cookie-from-transport
/// A client of the shop in the browser. The browser sends the `session` cookie by itself, so the client sends no
/// `Cookie` of its own. `csrf` is the token that the session gave at sign-in.
fn client(csrf: String) -> Result<api::Client<honig::browser::GlooTransport>, api::ClientError> {
    let transport = honig::browser::GlooTransport::new("/api")?;
    Ok(api::Client::new(transport).with_session_from_transport().with_csrf(csrf))
}
// ANCHOR_END: cookie-from-transport
