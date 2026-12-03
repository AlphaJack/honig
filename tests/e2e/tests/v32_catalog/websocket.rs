//! WebSockets. OpenAPI cannot describe them, so Honig generates nothing for them. The router of `layers` serves one as
//! a plain axum route beside the API, on the same `Arc` of the catalog.

use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use futures_util::{SinkExt, StreamExt};

use super::Shop;

// ANCHOR: websocket
/// The live updates of the catalog: a WebSocket that answers each message with how many products the catalog
/// contains. It is a route of axum beside the API, on the same `Arc` of the catalog.
pub(super) fn live(catalog: Arc<Shop>) -> axum::routing::MethodRouter {
    axum::routing::get(move |ws: WebSocketUpgrade| {
        let catalog = Arc::clone(&catalog);
        async move { ws.on_upgrade(move |socket| count_products(socket, catalog)) }
    })
}

async fn count_products(mut socket: WebSocket, catalog: Arc<Shop>) {
    while let Some(Ok(Message::Text(_))) = socket.recv().await {
        let count = catalog.count();
        if socket.send(Message::Text(count.to_string().into())).await.is_err() {
            break;
        }
    }
}
// ANCHOR_END: websocket

#[tokio::test]
async fn the_websocket_route_lives_beside_the_api() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = super::layers::shop(super::layers::Settings::default());
    tokio::spawn(async move {
        axum::serve(listener, router.into_make_service_with_connect_info::<std::net::SocketAddr>()).await
    });
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{address}/live")).await.unwrap();
    socket.send(tokio_tungstenite::tungstenite::Message::text("count")).await.unwrap();
    let answer = socket.next().await.unwrap().unwrap();
    assert_eq!(answer.into_text().unwrap().as_str(), "0");
}
