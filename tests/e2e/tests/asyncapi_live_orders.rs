//! Hand-written checks for the `live-orders` fixture: a description with WebSocket channels and no HTTP paths.

mod support;

use std::sync::{Arc, Mutex};

use e2e::asyncapi_live_orders::api::{self, Client, Server, operations as ops, server, types};
use honig::ReqwestTransport;
use honig::websocket::{Close, CloseFrame, HyperUpgrades, Keepalive, Message, Opening, Socket, accept_socket, open};
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::service::TowerToHyperService;

/// Answers each subscription with the order as packed, or as shipped once the client tracked it.
#[derive(Clone, Default)]
struct Shop {
    /// The parameters of each handshake that it accepted.
    handshakes: Arc<Mutex<Vec<ops::orders_socket::Params>>>,
}

/// The orders that one connection tracked.
#[derive(Default)]
struct Orders {
    tracked: Vec<String>,
}

impl server::Api for Shop {
    type OrdersSocket = Orders;

    async fn orders_socket(&self, req: ops::orders_socket::Request) -> Result<Orders, api::ApiError> {
        self.handshakes.lock().unwrap().push(req.params);
        Ok(Orders::default())
    }

    async fn receive_subscribe(
        &self,
        orders: &mut Orders,
        message: types::Subscribe,
    ) -> Result<types::Subscribed, Close<types::Subscribed>> {
        let status = if orders.tracked.contains(&message.order_id) {
            types::SubscribedStatus::Shipped
        } else {
            types::SubscribedStatus::Packed
        };
        Ok(types::Subscribed::new(message.order_id, status))
    }

    async fn receive_track(&self, orders: &mut Orders, message: types::Track) -> Result<(), CloseFrame> {
        orders.tracked.push(message.order_id);
        Ok(())
    }
}

/// Sends the handshake of a socket to `path` with the headers `headers` to the generated router of the fixture serving
/// `shop`.
async fn handshake_with(
    shop: Shop,
    path: &str,
    headers: &[(&'static str, &'static str)],
) -> (honig::Response, Opening) {
    let service = Server::new(shop).into_service();
    let uri = format!("http://shop.example.com{path}").parse().unwrap();
    let (mut req, mut opening) = open(uri, http::Version::HTTP_11).unwrap();
    *req.body_mut() = opening.frames().unwrap();
    req.headers_mut().insert(http::header::HOST, http::HeaderValue::from_static("shop.example.com"));
    for (name, value) in headers {
        req.headers_mut().insert(*name, http::HeaderValue::from_static(value));
    }
    (tower::ServiceExt::oneshot(service, req).await.unwrap(), opening)
}

/// Sends the handshake of a socket to `path` to the generated router of the fixture serving `shop`.
async fn handshake(shop: Shop, path: &str) -> (honig::Response, Opening) {
    handshake_with(shop, path, &[]).await
}

/// Opens a socket to the generated router of the fixture.
async fn connect() -> Socket {
    let (resp, opening) = handshake(Shop::default(), "/v1/eu/orders?locale=en").await;
    let (head, body) = resp.into_parts();
    opening.finish(&head, body.into_stream(), 1 << 16).unwrap().0
}

/// The handshake method gets the parameter of the address as its enum, and a value outside the enum never reaches it.
#[tokio::test]
async fn an_address_parameter_arrives_as_its_enum() {
    let shop = Shop::default();
    let (resp, _) = handshake(shop.clone(), "/v1/us/orders?locale=en").await;
    assert_eq!(resp.status(), http::StatusCode::SWITCHING_PROTOCOLS);
    let (resp, _) = handshake(shop.clone(), "/v1/mars/orders?locale=en").await;
    assert_eq!(resp.status(), http::StatusCode::BAD_REQUEST);
    let regions: Vec<types::OrdersRegion> = shop.handshakes.lock().unwrap().iter().map(|p| p.region).collect();
    assert_eq!(regions, [types::OrdersRegion::Us]);
}

/// Returns the parameters of a handshake to `eu` in German for the app version `4.2`, a page of 20 orders with
/// their items and totals.
fn german_page() -> ops::orders_socket::Params {
    ops::orders_socket::Params::builder()
        .region(types::OrdersRegion::Eu)
        .locale("de")
        .page_size(20)
        .include(vec![types::OrdersSocketIncludeItem::Items, types::OrdersSocketIncludeItem::Totals])
        .x_client_version("4.2")
        .build()
}

/// The handshake method gets each property of the query and of the headers of the binding as a typed parameter.
#[tokio::test]
async fn query_and_headers_arrive_typed() {
    let shop = Shop::default();
    let path = "/v1/eu/orders?locale=de&pageSize=20&include=items&include=totals";
    let (resp, _) = handshake_with(shop.clone(), path, &[("x-client-version", "4.2")]).await;
    assert_eq!(resp.status(), http::StatusCode::SWITCHING_PROTOCOLS);
    assert_eq!(*shop.handshakes.lock().unwrap(), [german_page()]);
}

/// A handshake without its required query parameter, or with a value of another type, never reaches the method.
#[tokio::test]
async fn a_missing_or_mistyped_query_parameter_is_refused() {
    let shop = Shop::default();
    for path in ["/v1/eu/orders", "/v1/eu/orders?locale=de&pageSize=many", "/v1/eu/orders?locale=de&include=taxes"] {
        let (resp, _) = handshake(shop.clone(), path).await;
        assert_eq!(resp.status(), http::StatusCode::BAD_REQUEST, "{path}");
    }
    assert!(shop.handshakes.lock().unwrap().is_empty());
}

/// A web page of another site gets `403`, and its handshake never reaches the handshake method: a browser sends its
/// cookies with a handshake from any site.
#[tokio::test]
async fn a_handshake_from_another_site_is_refused() {
    let shop = Shop::default();
    let path = "/v1/eu/orders?locale=en";
    let (resp, _) = handshake_with(shop.clone(), path, &[("origin", "https://evil.example")]).await;
    assert_eq!(resp.status(), http::StatusCode::FORBIDDEN);
    assert!(shop.handshakes.lock().unwrap().is_empty());
    let (resp, _) = handshake_with(shop, path, &[("origin", "http://shop.example.com")]).await;
    assert_eq!(resp.status(), http::StatusCode::SWITCHING_PROTOCOLS);
}

/// A client that leaves out the region of the address sends its default.
#[tokio::test]
async fn the_client_sends_the_default_of_an_address_parameter() {
    let shop = Shop::default();
    let client = Client::new(&serve(shop.clone()).await, ReqwestTransport::new()).unwrap();
    let params = ops::orders_socket::Params::builder().locale("en").build();
    assert_eq!(params.region, types::OrdersRegion::Eu);
    let mut orders = client.open_orders(params.clone()).await.unwrap();
    orders.receive_subscribe(types::Subscribe::new("A-17")).await.unwrap();
    assert_eq!(*shop.handshakes.lock().unwrap(), [params]);
}

/// Subscribes to `order` on the connection `orders`: the client's connection has the name of the server's.
async fn subscribe(orders: &mut api::client::OrdersSocket, order: &str) -> types::SubscribedStatus {
    orders.receive_subscribe(types::Subscribe::new(order)).await.unwrap().status
}

/// The client's connection to a channel has the name that the server and the operation of its handshake give it.
#[tokio::test]
async fn the_connection_of_the_client_is_named_as_the_server_names_it() {
    let client = Client::new(&serve(Shop::default()).await, ReqwestTransport::new()).unwrap();
    let mut orders = client.open_orders(german_page()).await.unwrap();
    assert_eq!(subscribe(&mut orders, "A-17").await, types::SubscribedStatus::Packed);
}

/// Serves `shop` on a local port and returns its base URL.
async fn serve(shop: Shop) -> String {
    let service = Server::new(shop).into_service();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let upgrades = HyperUpgrades::new(service.clone(), TokioExecutor::new());
            tokio::spawn(async move {
                let connection = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), TowerToHyperService::new(upgrades));
                let _closed: Result<(), hyper::Error> = connection.with_upgrades().await;
            });
        }
    });
    base
}

/// The client sends the parameters of the handshake in its path, query and headers, and the server decodes them as
/// they were.
#[tokio::test]
async fn the_client_sends_the_parameters_of_the_handshake() {
    let shop = Shop::default();
    let client = Client::new(&serve(shop.clone()).await, ReqwestTransport::new()).unwrap();
    let mut orders = client.open_orders(german_page()).await.unwrap();
    let reply = orders.receive_subscribe(types::Subscribe::new("A-17")).await.unwrap();
    assert_eq!(reply, types::Subscribed::new("A-17", types::SubscribedStatus::Packed));
    assert_eq!(*shop.handshakes.lock().unwrap(), [german_page()]);
}

/// The client takes a message it sends and a request it waits on in the same form: by value.
#[tokio::test]
async fn the_client_takes_a_message_and_a_request_by_value() {
    let client = Client::new(&serve(Shop::default()).await, ReqwestTransport::new()).unwrap();
    let mut orders = client.open_orders(german_page()).await.unwrap();
    orders.receive_track(types::Track::new("A-17")).await.unwrap();
    let reply = orders.receive_subscribe(types::Subscribe::new("A-17")).await.unwrap();
    assert_eq!(reply, types::Subscribed::new("A-17", types::SubscribedStatus::Shipped));
}

/// The server only replies, so `recv` returns none of its messages: a reply that no request waits for is an error.
#[tokio::test]
async fn a_reply_that_no_request_waits_for_is_an_error_of_recv() {
    let shop = support::loopback(|mut req: honig::Request| async move {
        let accepted = match accept_socket(&mut req) {
            Ok(accepted) => accepted,
            Err(refused) => return refused,
        };
        accepted.open(1 << 16, Keepalive::never(), |mut socket| async move {
            let reply = r#"{"type": "subscribed", "orderId": "A-17", "status": "packed"}"#;
            let _sent = socket.send(Message::Text(reply.to_owned())).await;
            while socket.recv().await.is_some() {}
        })
    });
    let mut orders = Client::new("http://shop.example.com", shop).unwrap().open_orders(german_page()).await.unwrap();
    let stray = orders.recv().await.unwrap();
    assert!(matches!(stray, Err(honig::ClientError::Decode { .. })), "{stray:?}");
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
