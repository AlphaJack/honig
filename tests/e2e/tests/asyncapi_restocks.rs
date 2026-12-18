//! Hand-written checks for the `restocks` fixture: an AsyncAPI 2.6 description, whose `publish` the server receives and
//! whose `subscribe` it sends.

use std::sync::Arc;
use std::time::Duration;

use e2e::asyncapi_restocks::api::{self, Server, operations as ops, server, types};
use honig::websocket::{CloseCode, CloseFrame, Message, Senders, Socket, open};

/// Holds 5 of every product in each warehouse, and keeps the connection of each warehouse.
#[derive(Clone, Default)]
struct Shop {
    warehouses: Arc<Senders<types::RestocksWarehouseWarehouse, ops::restocks_warehouse_socket::Sender>>,
}

/// One connection: it tells the client the stock of each product that it restocks.
struct Restocks {
    sender: ops::restocks_warehouse_socket::Sender,
}

impl server::Api for Shop {
    type RestocksWarehouseSocket = Restocks;

    async fn restocks_warehouse_socket(
        &self,
        req: ops::restocks_warehouse_socket::Request,
    ) -> Result<Restocks, api::ApiError> {
        self.warehouses.insert(req.params.warehouse, req.sender.clone());
        Ok(Restocks { sender: req.sender })
    }

    async fn receive_restock(&self, restocks: &mut Restocks, message: types::Restock) -> Result<(), CloseFrame> {
        let restocked = types::Restocked::new(message.product_id, 5 + i64::from(message.quantity));
        restocks
            .sender
            .send_restocked(restocked)
            .await
            .map_err(|closed| CloseFrame::new(CloseCode::GOING_AWAY, closed.to_string()))
    }
}

/// Opens a socket to `path` on the generated router of the fixture, or returns the status that refused it.
async fn connect(path: &str) -> Result<Socket, http::StatusCode> {
    connect_to(Shop::default(), path).await
}

/// Opens a socket to `path` on the generated router of the fixture serving `shop`, or returns the status that
/// refused it.
async fn connect_to(shop: Shop, path: &str) -> Result<Socket, http::StatusCode> {
    let service = Server::new(shop).into_service();
    let uri = format!("http://shop.example.com{path}").parse().unwrap();
    let (mut req, mut opening) = open(uri, http::Version::HTTP_11).unwrap();
    *req.body_mut() = opening.frames().unwrap();
    req.headers_mut().insert(http::header::HOST, http::HeaderValue::from_static("shop.example.com"));
    let resp = tower::ServiceExt::oneshot(service, req).await.unwrap();
    if resp.status() != http::StatusCode::SWITCHING_PROTOCOLS {
        return Err(resp.status());
    }
    let (head, body) = resp.into_parts();
    Ok(opening.finish(&head, body.into_stream(), 1 << 16).unwrap().0)
}

/// The server receives what a client publishes and sends what it subscribes to.
#[tokio::test]
async fn the_server_receives_publish_and_sends_subscribe() {
    let mut socket = connect("/restocks/north").await.unwrap();
    let restock = r#"{"type":"restock","productId":"A-17","quantity":12}"#;
    socket.send(Message::Text(restock.to_owned())).await.unwrap();
    let Some(Ok(Message::Text(restocked))) = socket.recv().await else { panic!("nothing sent") };
    assert_eq!(serde_json::from_str::<types::Restocked>(&restocked).unwrap(), types::Restocked::new("A-17", 17));
}

/// The server URL `wss://shop.example.com/v2` puts each address under `/v2`, as the path of an HTTP server does.
#[tokio::test]
async fn a_socket_opens_under_the_path_of_its_server() {
    let mut socket = connect("/v2/restocks/south").await.unwrap();
    let restock = r#"{"type":"restock","productId":"A-17","quantity":1}"#;
    socket.send(Message::Text(restock.to_owned())).await.unwrap();
    let Some(Ok(Message::Text(restocked))) = socket.recv().await else { panic!("nothing sent") };
    assert_eq!(serde_json::from_str::<types::Restocked>(&restocked).unwrap(), types::Restocked::new("A-17", 6));
}

/// The parameter's schema `enum` is the enum of the address: a warehouse outside it never reaches the handshake method.
#[tokio::test]
async fn an_unknown_warehouse_is_refused() {
    assert_eq!(connect("/restocks/east").await.err(), Some(http::StatusCode::BAD_REQUEST));
}

/// Waits until the connection of `warehouse` in `shop` is gone, or fails after a few seconds.
async fn gone(shop: &Shop, warehouse: types::RestocksWarehouseWarehouse) {
    for _ in 0..500 {
        if shop.warehouses.get(&warehouse).is_none() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the connection of {warehouse:?} stays after it closed");
}

/// A connection leaves the senders once it closes: nothing in the shop removes it.
#[tokio::test]
async fn a_closed_connection_leaves_the_senders() {
    let shop = Shop::default();
    let mut socket = connect_to(shop.clone(), "/restocks/north").await.unwrap();
    let north = types::RestocksWarehouseWarehouse::North;
    assert!(shop.warehouses.get(&north).is_some());
    socket.close(CloseFrame::new(CloseCode::NORMAL_CLOSURE, "done")).await;
    while socket.recv().await.is_some() {}
    gone(&shop, north).await;
}

/// A newer connection of a warehouse replaces the one before it, and the close of the older one leaves it in place.
#[tokio::test]
async fn a_newer_connection_stays_after_the_older_one_closes() {
    let shop = Shop::default();
    let mut older = connect_to(shop.clone(), "/restocks/north").await.unwrap();
    let mut newer = connect_to(shop.clone(), "/restocks/north").await.unwrap();
    older.close(CloseFrame::new(CloseCode::NORMAL_CLOSURE, "replaced")).await;
    while older.recv().await.is_some() {}
    let north = types::RestocksWarehouseWarehouse::North;
    let sender = shop.warehouses.get(&north).expect("the newer connection is kept");
    sender.send_restocked(types::Restocked::new("A-17", 3)).await.unwrap();
    let Some(Ok(Message::Text(restocked))) = newer.recv().await else { panic!("nothing pushed") };
    assert_eq!(serde_json::from_str::<types::Restocked>(&restocked).unwrap(), types::Restocked::new("A-17", 3));
}
