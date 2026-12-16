//! Hand-written checks for the `live-orders` fixture: a description with WebSocket channels and no HTTP paths.

use std::sync::{Arc, Mutex};

use e2e::asyncapi_live_orders::api::{self, Server, operations as ops, server, types};
use honig::websocket::{CloseFrame, Message, Opening, Socket, open};

/// Answers each subscription with the order as packed, or as shipped once the client tracked it.
#[derive(Default)]
struct Shop {
    /// The region of each connection that it accepted.
    regions: Arc<Mutex<Vec<types::OrdersRegion>>>,
}

/// The orders that one connection tracked.
#[derive(Default)]
struct Orders {
    tracked: Vec<String>,
}

impl server::Api for Shop {
    type OrdersSocket = Orders;

    async fn orders_socket(&self, req: ops::orders_socket::Request) -> Result<Orders, api::ApiError> {
        self.regions.lock().unwrap().push(req.params.region);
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

/// Sends the handshake of a socket to `path` to `server`, the generated router of the fixture, from a web page at
/// `origin`.
async fn handshake(server: Server<Shop>, path: &str, origin: Option<&'static str>) -> (honig::Response, Opening) {
    let uri = format!("http://shop.example.com{path}").parse().unwrap();
    let (mut req, mut opening) = open(uri, http::Version::HTTP_11).unwrap();
    *req.body_mut() = opening.frames().unwrap();
    req.headers_mut().insert(http::header::HOST, http::HeaderValue::from_static("shop.example.com"));
    if let Some(origin) = origin {
        req.headers_mut().insert(http::header::ORIGIN, http::HeaderValue::from_static(origin));
    }
    (tower::ServiceExt::oneshot(server.into_service(), req).await.unwrap(), opening)
}

/// Opens a socket to the generated router of the fixture.
async fn connect() -> Socket {
    let (resp, opening) = handshake(Server::new(Shop::default()), "/v1/eu/orders", None).await;
    let (head, body) = resp.into_parts();
    opening.finish(&head, body.into_stream(), 1 << 16).unwrap().0
}

/// The handshake method gets the parameter of the address as its enum, and a value outside the enum never reaches it.
#[tokio::test]
async fn an_address_parameter_arrives_as_its_enum() {
    let shop = Shop::default();
    let regions = Arc::clone(&shop.regions);
    let (resp, _) = handshake(Server::new(shop), "/v1/us/orders", None).await;
    assert_eq!(resp.status(), http::StatusCode::SWITCHING_PROTOCOLS);
    let shop = Shop { regions: Arc::clone(&regions) };
    let (resp, _) = handshake(Server::new(shop), "/v1/mars/orders", None).await;
    assert_eq!(resp.status(), http::StatusCode::BAD_REQUEST);
    assert_eq!(*regions.lock().unwrap(), [types::OrdersRegion::Us]);
}

/// A web page of another site gets `403`, and its handshake never reaches the handshake method: a browser sends its
/// cookies with a handshake from any site.
#[tokio::test]
async fn a_handshake_from_another_site_is_refused() {
    let shop = Shop::default();
    let regions = Arc::clone(&shop.regions);
    let (resp, _) = handshake(Server::new(shop), "/v1/eu/orders", Some("https://evil.example")).await;
    assert_eq!(resp.status(), http::StatusCode::FORBIDDEN);
    assert!(regions.lock().unwrap().is_empty());
    let (resp, _) = handshake(Server::new(Shop::default()), "/v1/eu/orders", Some("http://shop.example.com")).await;
    assert_eq!(resp.status(), http::StatusCode::SWITCHING_PROTOCOLS);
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
