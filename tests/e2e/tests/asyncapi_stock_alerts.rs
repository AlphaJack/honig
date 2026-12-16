//! Hand-written checks for the `stock-alerts` fixture: a server whose one message is a `oneOf`.

use e2e::asyncapi_stock_alerts::api::{self, Server, operations as ops, server, types};
use honig::websocket::{Message, open};

/// A restock of `A-17`, as the warehouse gets it.
const RESTOCKED: &str = r#"{"type":"restocked","productId":"A-17","quantity":12}"#;

/// Tells each connection, as it opens, that `A-17` is back in stock.
struct Shop;

/// One connection, which only receives alerts.
struct Alerts;

impl server::AlertsSocket for Alerts {}

impl server::Api for Shop {
    type AlertsSocket = Alerts;

    async fn alerts_socket(&self, req: ops::alerts_socket::Request) -> Result<Alerts, api::ApiError> {
        let alert: types::Alert = serde_json::from_str(RESTOCKED).expect("the alert is valid");
        req.sender.clone().send_alert(alert).await.expect("a connection that has not opened takes messages");
        Ok(Alerts)
    }
}

/// The only message of the server goes out as itself, though its type is a union of its own.
#[tokio::test]
async fn the_only_message_of_the_server_goes_out_as_itself() {
    let service = Server::new(Shop).into_service();
    let (mut req, mut opening) =
        open("http://shop.example.com/alerts".parse().unwrap(), http::Version::HTTP_11).unwrap();
    *req.body_mut() = opening.frames().unwrap();
    req.headers_mut().insert(http::header::HOST, http::HeaderValue::from_static("shop.example.com"));
    let (head, body) = tower::ServiceExt::oneshot(service, req).await.unwrap().into_parts();
    let mut socket = opening.finish(&head, body.into_stream(), 1 << 16).unwrap().0;
    let Some(Ok(Message::Text(pushed))) = socket.recv().await else { panic!("nothing pushed") };
    assert_eq!(pushed, RESTOCKED);
}
