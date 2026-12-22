//! The cost of a WebSocket connection.
//!
//! The generated server of `tests/fixtures/asyncapi/live-orders.yaml` runs against a hand-written axum socket that
//! answers the same messages. Both run under hyper on an in-memory pipe, and a client written out frame by frame talks
//! to them.

use std::error::Error;

use crate::asyncapi_live_orders::api::{ApiError, Problem, Server, operations, server, types};
use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::http::{Request, Response};
use axum::response::IntoResponse;
use axum::routing::any;
use honig::websocket::hyper::Handoff;
use honig::websocket::{Close, CloseFrame};
use hyper::body::{Body, Incoming};
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::service::TowerToHyperService;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tower::Service;

const HANDSHAKE: &[u8] = b"GET /v1/eu/orders?locale=en HTTP/1.1\r\nHost: shop.example.com\r\nUpgrade: websocket\r\n\
Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n";
const SUBSCRIBE: &[u8] = br#"{"type":"subscribe","orderId":"A-17","requestId":7}"#;
/// The length of the reply to [`SUBSCRIBE`]: `{"type":"subscribed","orderId":"A-17","status":"packed","requestId":7}`.
const SUBSCRIBED: usize = 70;
/// A masked close frame with the code 1000.
const CLOSE: &[u8] = b"\x88\x82\0\0\0\0\x03\xe8";

/// One kind of connection: `writes` writes of `batch` subscriptions each, every one answered.
#[derive(Debug)]
pub struct Socket {
    /// The kind of connection, as the tables show it.
    pub name: &'static str,
    writes: usize,
    batch: usize,
    /// At most how many times the allocations of the baseline.
    pub max_allocs: f64,
    /// At most how many times the time of the baseline in a release build.
    pub max_time: f64,
}

/// Every kind of connection.
pub const SOCKETS: [Socket; 2] = [
    Socket { name: "ws_connection", writes: 10, batch: 1, max_allocs: 1.15, max_time: 1.0 },
    // With SIMD, `sonic-rs` decodes a 37-byte message slower than the baseline's `serde_json`.
    Socket { name: "ws_pipelined", writes: 4, batch: 16, max_allocs: 1.55, max_time: 1.4 },
];

/// The size of one message, as the tables show it.
pub const SIZE: usize = SUBSCRIBE.len();
/// The length byte of a masked `Subscribe` frame: it fits the 7 bits of a short frame.
#[expect(clippy::cast_possible_truncation, reason = "a short frame is at most 125 bytes, checked below")]
const MASKED_SIZE: u8 = 0x80 | SIZE as u8;
const _: () = assert!(SIZE <= 125);

/// The languages that the shop writes order statuses in.
const LOCALES: [&str; 2] = ["en", "de"];

/// Answers each subscription with the order as packed.
#[derive(Clone, Copy, Debug)]
struct Shop;

impl server::Api for Shop {
    type OrdersSocket = ();

    async fn orders_socket(&self, req: operations::orders_socket::Request) -> Result<(), ApiError> {
        if LOCALES.contains(&req.params.locale.as_str()) {
            Ok(())
        } else {
            Err(ApiError::from(Problem::new(StatusCode::BAD_REQUEST, "no order statuses in this locale")))
        }
    }

    async fn receive_subscribe(
        &self,
        (): &mut (),
        message: types::Subscribe,
    ) -> Result<types::Subscribed, Close<types::Subscribed>> {
        Ok(types::Subscribed::new(message.order_id, types::SubscribedStatus::Packed))
    }

    async fn receive_track(&self, (): &mut (), message: types::Track) -> Result<(), CloseFrame> {
        std::hint::black_box(message.order_id);
        Ok(())
    }
}

#[derive(Deserialize)]
struct Subscribe {
    r#type: String,
    #[serde(rename = "orderId")]
    order_id: String,
    #[serde(rename = "requestId")]
    request_id: Option<i64>,
}

#[derive(Serialize)]
struct Subscribed {
    r#type: &'static str,
    #[serde(rename = "orderId")]
    order_id: String,
    status: &'static str,
    #[serde(rename = "requestId", skip_serializing_if = "Option::is_none")]
    request_id: Option<i64>,
}

async fn orders(
    axum::extract::RawQuery(query): axum::extract::RawQuery,
    upgrade: WebSocketUpgrade,
) -> axum::response::Response {
    let locale = query.as_deref().and_then(|q| q.split('&').find_map(|pair| pair.strip_prefix("locale=")));
    if !locale.is_some_and(|l| LOCALES.contains(&l)) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    upgrade.on_upgrade(answer)
}

async fn answer(mut socket: WebSocket) {
    while let Some(Ok(message)) = socket.recv().await {
        let Message::Text(text) = message else { continue };
        let Ok(subscribe) = serde_json::from_str::<Subscribe>(&text) else { return };
        if subscribe.r#type != "subscribe" {
            return;
        }
        let reply = Subscribed {
            r#type: "subscribed",
            order_id: subscribe.order_id,
            status: "packed",
            request_id: subscribe.request_id,
        };
        let Ok(reply) = serde_json::to_string(&reply) else { return };
        if socket.send(Message::Text(reply.into())).await.is_err() {
            return;
        }
    }
}

/// The generated server, ready for hyper's HTTP/1.1 upgrades.
#[must_use]
pub fn generated()
-> impl Service<Request<Incoming>, Response = Response<honig::Body>, Error = std::convert::Infallible, Future: Send>
+ Clone
+ Send
+ 'static {
    Handoff::new(Server::new(Shop).into_service(), TokioExecutor::new())
}

/// The hand-written axum baseline.
pub fn baseline() -> Router {
    Router::new().route("/v1/{region}/orders", any(orders))
}

/// Runs one connection of `socket` against `service`, then decodes each reply into `replies` when it is given.
///
/// # Panics
///
/// When the pipe closes before the server answers, or a reply is not JSON.
pub async fn connection<S, B>(service: S, socket: &Socket, mut replies: Option<&mut Vec<Value>>)
where
    S: Service<Request<Incoming>, Response = Response<B>> + Clone,
    S::Error: Into<Box<dyn Error + Send + Sync>>,
    B: Body + 'static,
    B::Error: Into<Box<dyn Error + Send + Sync>>,
{
    let (mut client, io) = tokio::io::duplex(1 << 16);
    let serve = async {
        let conn = hyper::server::conn::http1::Builder::new()
            .serve_connection(TokioIo::new(io), TowerToHyperService::new(service));
        let _ignored = conn.with_upgrades().await;
    };
    let talk = async {
        let mut buf = [0_u8; 4096];
        client.write_all(HANDSHAKE).await.expect("the handshake");
        read_head(&mut client, &mut buf).await;
        let frame = [&[0x81, MASKED_SIZE, 0, 0, 0, 0][..], SUBSCRIBE].concat();
        let batch = frame.repeat(socket.batch);
        let answered = socket.batch * (2 + SUBSCRIBED);
        for _ in 0..socket.writes {
            client.write_all(&batch).await.expect("a batch");
            client.read_exact(&mut buf[..answered]).await.expect("its replies");
            if let Some(replies) = replies.as_deref_mut() {
                let frames = buf[..answered].chunks(2 + SUBSCRIBED);
                replies.extend(frames.map(|f| serde_json::from_slice(&f[2..]).unwrap_or(Value::Null)));
            }
        }
        client.write_all(CLOSE).await.expect("the close");
        client.read_exact(&mut buf[..4]).await.expect("the close reply");
        client.shutdown().await.expect("the end");
        while client.read(&mut buf).await.is_ok_and(|n| n > 0) {}
    };
    tokio::join!(serve, talk);
}

/// Reads up to the end of the head of the response.
async fn read_head(client: &mut DuplexStream, buf: &mut [u8]) {
    let mut at = 0;
    while !buf[..at].ends_with(b"\r\n\r\n") {
        at += client.read(&mut buf[at..=at]).await.expect("the head");
    }
}

/// Checks that both sides answer `socket` alike.
///
/// # Errors
/// The replies differ.
pub async fn same_answer(socket: &Socket) -> Result<(), String> {
    let (mut generated_side, mut baseline_side) = (vec![], vec![]);
    connection(generated(), socket, Some(&mut generated_side)).await;
    connection(baseline(), socket, Some(&mut baseline_side)).await;
    if generated_side == baseline_side && generated_side.len() == socket.writes * socket.batch {
        return Ok(());
    }
    Err(format!("{}: the generated side answers {generated_side:?}, the baseline {baseline_side:?}", socket.name))
}
