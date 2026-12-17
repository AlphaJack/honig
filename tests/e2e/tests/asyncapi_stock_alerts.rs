//! Hand-written checks for the `stock-alerts` fixture: a server whose one message is a `oneOf`, and whose handshake
//! asks for the key of its server and the token of its operation.

use e2e::asyncapi_stock_alerts::api::{self, Server, operations as ops, server, types};
use honig::http::StatusCode;
use honig::websocket::{Message, Opening, open};
use honig::{Granted, Request, Response};

/// The key of a warehouse.
const KEY: &str = "warehouse-key";

/// A restock of `A-17`, as the warehouse gets it.
const RESTOCKED: &str = r#"{"type":"restocked","productId":"A-17","quantity":12}"#;

/// Tells each connection, as it opens, that `A-17` is back in stock.
struct Shop;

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
        let alert: types::Alert = serde_json::from_str(RESTOCKED).expect("the alert is valid");
        req.sender.clone().send_alert(alert).await.expect("a connection that has not opened takes messages");
        Ok(Alerts)
    }
}

/// Sends a handshake to the shop with the headers `headers`, and returns the answer with what opens the socket.
async fn handshake(headers: &[(&'static str, &'static str)]) -> (Response, Opening) {
    let service = Server::new(Shop).into_service();
    let (mut req, mut opening) =
        open("http://shop.example.com/alerts".parse().unwrap(), http::Version::HTTP_11).unwrap();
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
