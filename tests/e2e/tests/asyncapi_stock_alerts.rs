//! Hand-written checks for the `stock-alerts` fixture: a server whose one message is a `oneOf`, at an address with a
//! parameter, and whose handshake asks for the key of its server and the token of its operation.

use std::sync::{Arc, Mutex};

use e2e::asyncapi_stock_alerts::api::{self, Client, Server, operations as ops, server, types};
use honig::http::StatusCode;
use honig::websocket::{HyperUpgrades, Message, Opening, open};
use honig::{Granted, Request, ReqwestTransport, Response};
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::service::TowerToHyperService;

/// The key of a warehouse.
const KEY: &str = "warehouse-key";

/// A restock of `A-17`, as the warehouse gets it.
const RESTOCKED: &str = r#"{"type":"restocked","productId":"A-17","quantity":12}"#;

/// Tells each connection, as it opens, that `A-17` is back in stock, and records the feed of each.
#[derive(Clone, Default)]
struct Shop {
    feeds: Arc<Mutex<Vec<String>>>,
}

/// One connection, which only receives alerts.
struct Alerts;

impl server::AlertsSocket for Alerts {}

impl server::Api for Shop {
    type Warehouse = ();
    type Staff = ();
    type AlertsSocket = Alerts;

    async fn verify_warehouse(&self, credential: &str, _: &Request) -> Result<Option<()>, api::ApiError> {
        Ok((credential == KEY).then_some(()))
    }

    /// `reader` may read the stock.
    async fn verify_staff(
        &self,
        credential: &str,
        _: &Request,
    ) -> Result<Option<Granted<(), ops::StaffScope>>, api::ApiError> {
        Ok((credential == "reader").then(|| Granted::new((), vec![ops::StaffScope::StockRead])))
    }

    async fn alerts_socket(&self, req: ops::alerts_socket::Request<Self>) -> Result<Alerts, api::ApiError> {
        self.feeds.lock().unwrap().push(req.params.feed.clone());
        let alert: types::Alert = serde_json::from_str(RESTOCKED).expect("the alert is valid");
        req.sender.clone().send_alert(alert).await.expect("a connection that has not opened takes messages");
        Ok(Alerts)
    }
}

/// Sends a handshake to the shop with the headers `headers`, and returns the answer with what opens the socket.
async fn handshake(headers: &[(&'static str, &'static str)]) -> (Response, Opening) {
    let service = Server::new(Shop::default()).into_service();
    let (mut req, mut opening) =
        open("http://shop.example.com/alerts/north".parse().unwrap(), http::Version::HTTP_11).unwrap();
    *req.body_mut() = opening.frames().unwrap();
    req.headers_mut().insert(http::header::HOST, http::HeaderValue::from_static("shop.example.com"));
    for (name, value) in headers {
        req.headers_mut().insert(*name, http::HeaderValue::from_static(value));
    }
    (tower::ServiceExt::oneshot(service, req).await.unwrap(), opening)
}

/// The only message of the server goes out as itself, though its type is a union of its own.
#[tokio::test]
async fn the_only_message_of_the_server_goes_out_as_itself() {
    let (resp, opening) = handshake(&[("x-warehouse-key", KEY), ("authorization", "Bearer reader")]).await;
    let (head, body) = resp.into_parts();
    let mut socket = opening.finish(&head, body.into_stream(), 1 << 16).unwrap().0;
    let Some(Ok(Message::Text(pushed))) = socket.recv().await else { panic!("nothing pushed") };
    assert_eq!(pushed, RESTOCKED);
}

/// The key of the server alone opens no connection: the operation asks for a token too.
#[tokio::test]
async fn a_handshake_needs_the_security_of_the_server_and_of_the_operation() {
    let (resp, _) = handshake(&[("x-warehouse-key", KEY)]).await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

/// The client writes an address value with the characters that a path segment allows as they are, and
/// percent-encodes `/`, `?`, `#` and a space. The server decodes each back.
#[tokio::test]
async fn an_address_value_keeps_the_characters_of_a_path_segment() {
    for (feed, path) in [("north@restock:7,b", "/alerts/north@restock:7,b"), ("a b/c?d#e", "/alerts/a%20b%2Fc%3Fd%23e")]
    {
        let (shop, paths) = (Shop::default(), Arc::default());
        let base = serve(shop.clone(), Arc::clone(&paths)).await;
        let client = Client::new(&base, ReqwestTransport::new()).unwrap().with_warehouse(KEY).with_staff("reader");
        let mut alerts = client.open_alerts(ops::alerts_socket::Params::new(feed)).await.unwrap();
        assert!(alerts.recv().await.is_some());
        assert_eq!(*paths.lock().unwrap(), [path]);
        assert_eq!(*shop.feeds.lock().unwrap(), [feed]);
    }
}

/// Serves `shop` on a local port, recording the path of each request as it arrived in `paths`, and returns its base
/// URL.
async fn serve(shop: Shop, paths: Arc<Mutex<Vec<String>>>) -> String {
    let service = Server::new(shop).into_service();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let upgrades = TowerToHyperService::new(HyperUpgrades::new(service.clone(), TokioExecutor::new()));
            let paths = Arc::clone(&paths);
            let recording = hyper::service::service_fn(move |req: http::Request<hyper::body::Incoming>| {
                paths.lock().unwrap().push(req.uri().path().to_owned());
                hyper::service::Service::call(&upgrades, req)
            });
            tokio::spawn(async move {
                let connection =
                    hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), recording);
                let _closed: Result<(), hyper::Error> = connection.with_upgrades().await;
            });
        }
    });
    base
}
