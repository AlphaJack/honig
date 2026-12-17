//! The support chat: a shopper asks a question over a WebSocket beside the HTTP API, and the answer of the staff comes
//! back on the same connection.

use std::sync::Arc;

use honig::ReqwestTransport;
use honig::websocket::HyperUpgrades;
use hyper_util::rt::TokioExecutor;
use shop::api::internal::{self, operations::answer_question};
use shop::api::public::{self as api, types};
use shop::{AccountId, Shop, demo};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let shop = Arc::new(Shop::default().with_session("s-ann", "c-ann", AccountId(0)));
    // After `101 Switching Protocols` hyper hands over the connection: `HyperUpgrades` gives its bytes to the socket.
    let public = HyperUpgrades::new(api::Server::new(Arc::clone(&shop)).into_service(), TokioExecutor::new());
    let router = axum::Router::new()
        .nest_service("/api/v1", public)
        .nest_service("/api/internal/v1", internal::Server::new(shop).into_service());
    let addr = demo::serve(router).await?;

    // Without a session the client does not send the handshake: the shop would refuse it, as it refuses a request.
    let visitor = api::Client::new(format!("http://{addr}/api/v1").as_str(), ReqwestTransport::new())?;
    if let Err(refused) = visitor.open_support().await {
        println!("without a session: {refused}");
    }

    // The handshake carries the session cookie as a request does, and so does each reconnect.
    let mut chat = visitor.with_session("s-ann".to_owned()).open_support().await?;
    let text = "Is the acacia honey raw?";
    let received = chat.ask_question(&types::Question::builder().text(text).build()?).await?;
    println!("asked:             question {} from Ann: \"{text}\"", received.id);

    // A member of the staff answers over HTTP, and the shop pushes the answer to the shopper's connection.
    let staff = internal::Client::new(format!("http://{addr}/api/internal/v1").as_str(), ReqwestTransport::new())?
        .with_bearer(shop::TOKEN);
    let answer = internal::types::StaffAnswer::builder().staff("Bea").text("Yes: it is never heated.").build()?;
    staff.answer_question(answer_question::Params::new(received.id, answer)).await?.into_result()?;
    if let Some(Ok(types::SupportServerMessage::Answer(answer))) = chat.recv().await {
        println!("answered:          answer to {} from {}: \"{}\"", answer.question, answer.staff, answer.text);
    }
    Ok(())
}
