//! Hand-written checks for the `live-orders` fixture: a description with WebSocket channels and no HTTP paths.

use e2e::asyncapi_live_orders::api::{self, Server, server, types};
use honig::websocket::{CloseFrame, Message, Socket, open};

/// Answers each subscription with the order as packed, or as shipped once the client tracked it.
struct Shop;

/// The orders that one connection tracked.
#[derive(Default)]
struct Orders {
    tracked: Vec<String>,
}

impl server::Api for Shop {
    type OrdersSocket = Orders;

    async fn orders_socket(&self, _: &http::request::Parts) -> Result<Orders, api::ApiError> {
        Ok(Orders::default())
    }
}

impl server::OrdersSocket for Orders {
    async fn receive_subscribe(&mut self, message: types::Subscribe) -> Result<types::Subscribed, CloseFrame> {
        let status = if self.tracked.contains(&message.order_id) {
            types::SubscribedStatus::Shipped
        } else {
            types::SubscribedStatus::Packed
        };
        Ok(types::Subscribed::new(message.order_id, status))
    }

    async fn receive_track(&mut self, message: types::Track) -> Result<(), CloseFrame> {
        self.tracked.push(message.order_id);
        Ok(())
    }
}

/// Opens a socket to the generated router of the fixture.
async fn connect() -> Socket {
    let service = Server::new(Shop).into_service();
    let (mut req, mut opening) =
        open("http://shop.example.com/v1/orders".parse().unwrap(), http::Version::HTTP_11).unwrap();
    *req.body_mut() = opening.frames().unwrap();
    req.headers_mut().insert(http::header::HOST, http::HeaderValue::from_static("shop.example.com"));
    let resp = tower::ServiceExt::oneshot(service, req).await.unwrap();
    let (head, body) = resp.into_parts();
    opening.finish(&head, body.into_stream(), 1 << 16).unwrap().0
}

/// Sends `text` and returns the next message of the server as a subscription status.
async fn ask(socket: &mut Socket, text: &str) -> types::Subscribed {
    socket.send(Message::Text(text.to_owned())).await.unwrap();
    let Some(Ok(Message::Text(reply))) = socket.recv().await else { panic!("no reply") };
    serde_json::from_str(&reply).unwrap()
}

/// The router of a description without paths opens its channel and answers a message on it.
#[tokio::test]
async fn a_channel_without_paths_is_served() {
    let mut socket = connect().await;
    let reply = ask(&mut socket, r#"{"type":"subscribe","orderId":"A-17"}"#).await;
    assert_eq!(reply, types::Subscribed::new("A-17", types::SubscribedStatus::Packed));
}

/// Each message goes to the method of its operation: `track` gets no answer, and the next reply shows that its method
/// ran on the same connection.
#[tokio::test]
async fn each_message_goes_to_the_method_of_its_operation() {
    let mut socket = connect().await;
    socket.send(Message::Text(r#"{"type":"track","orderId":"A-17"}"#.to_owned())).await.unwrap();
    let reply = ask(&mut socket, r#"{"type":"subscribe","orderId":"A-17"}"#).await;
    assert_eq!(reply, types::Subscribed::new("A-17", types::SubscribedStatus::Shipped));
}
