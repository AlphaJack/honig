//! Hand-written checks for the `price-feed` fixture: channels at one address over one connection, replies on other
//! channels and messages the server pushes. Its handshake asks for a key or a staff token.

use crate::support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use e2e::asyncapi_price_feed::api::{self, Client, Server, operations as ops, server, types};
use futures_util::{StreamExt as _, TryStreamExt as _};
use honig::websocket::hyper::{Handoff, Inbound};
use honig::websocket::{Close, CloseCode, CloseFrame, Keepalive, Message, accept_socket, open};
use honig::{Body, ClientError, Credential, Granted, Request, ReqwestTransport, websocket};
use hyper::body::Incoming;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::service::TowerToHyperService;
use std::convert::Infallible;
use subtle::ConstantTimeEq as _;

/// The key of a service.
const KEY: &str = "service-key";

/// A product that the feed no longer carries.
const RETIRED: &str = "MUG-0";

/// The price of every product that the feed carries.
const PRICE: f64 = 12.5;

/// Records who opened each connection. With `restarting` the first connection goes away, as on a deploy.
#[derive(Clone, Default)]
struct Feed {
    openers: Arc<Mutex<Vec<String>>>,
    restarting: Arc<AtomicBool>,
}

impl server::Api for Feed {
    type Key = ();
    type Staff = String;
    type FeedSocket = ();

    async fn verify_key(&self, credential: &str, _: &Request) -> Result<Option<()>, api::ApiError> {
        Ok(bool::from(credential.as_bytes().ct_eq(KEY.as_bytes())).then_some(()))
    }

    /// `reader` may read the prices, `writer` only change them.
    async fn verify_staff(
        &self,
        credential: &str,
        _: &Request,
    ) -> Result<Option<Granted<String, ops::StaffScope>>, api::ApiError> {
        let scope = match credential {
            "reader" => ops::StaffScope::PricesRead,
            "writer" => ops::StaffScope::PricesWrite,
            _ => return Ok(None),
        };
        Ok(Some(Granted::new(credential.to_owned(), vec![scope])))
    }

    async fn feed_socket(&self, req: ops::feed_socket::Request<Self>) -> Result<(), api::ApiError> {
        let opener = match req.security {
            ops::feed_socket::Security::Key(()) => "a service".to_owned(),
            ops::feed_socket::Security::Staff(name) => name,
        };
        self.openers.lock().unwrap().push(opener);
        // Before the connection opens: the heartbeat waits for it, and so does the close of a server going away.
        let sender = req.sender;
        sender.heartbeat(heartbeat()).await?;
        if self.restarting.swap(false, Ordering::SeqCst) {
            sender.close(CloseFrame::new(CloseCode::GOING_AWAY, "restarting")).await?;
        }
        Ok(())
    }

    /// The pong carries back when the client sent the ping. The server copies the `reqid` itself.
    async fn receive_ping(&self, (): &mut (), ping: types::Ping) -> Result<types::Pong, Close<types::Pong>> {
        let mut pong = types::Pong::new();
        pong.sent_at = ping.sent_at;
        Ok(pong)
    }

    /// The price of each product of the subscription.
    async fn subscribe(
        &self,
        (): &mut (),
        message: types::Subscribe,
    ) -> Result<types::SubscribeReply, Close<types::SubscribeReply>> {
        let mut info = types::PriceInfo::new();
        info.data = message.products.map(|products| products.into_iter().map(|p| (p, PRICE.into())).collect());
        Ok(info.into())
    }

    /// A retired product gets the error status, then the close: the feed carries it no more.
    async fn unsubscribe(
        &self,
        (): &mut (),
        message: types::Unsubscribe,
    ) -> Result<types::SubscriptionStatus, Close<types::SubscriptionStatus>> {
        if message.products.iter().flatten().any(|p| p == RETIRED) {
            let status = types::SubscriptionStatusError::new(format!("{RETIRED} is retired")).into();
            return Err(Close::after(status, CloseFrame::new(CloseCode::POLICY_VIOLATION, "retired product")));
        }
        Ok(types::SubscriptionStatusSuccess::new(1, "prices").into())
    }
}

/// A heartbeat, which the handshake of each connection sends.
fn heartbeat() -> types::Heartbeat {
    let mut beat = types::Heartbeat::new();
    beat.event = Some(types::HeartbeatEvent);
    beat
}

/// Serves `feed` on a local port and returns its base URL.
async fn serve_feed(feed: Feed) -> String {
    serve_service(Server::new(feed).into_service()).await
}

/// Serves `service` on a local port and returns its base URL.
async fn serve_service<S>(service: S) -> String
where
    S: tower::Service<http::Request<Inbound<Incoming>>, Response = honig::Response, Error = Infallible>
        + Clone
        + Send
        + 'static,
    S::Future: Send,
{
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let upgrades = Handoff::new(service.clone(), TokioExecutor::new());
            tokio::spawn(async move {
                let connection = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), TowerToHyperService::new(upgrades));
                let _closed = connection.with_upgrades().await;
            });
        }
    });
    base
}

/// Serves a feed on a local port and returns its base URL.
async fn serve() -> String {
    serve_feed(Feed::default()).await
}

/// A client of the feed at `base` with the key of a service.
fn client(base: &str) -> Client {
    Client::new(base, ReqwestTransport::new()).unwrap().with_key(KEY)
}

/// The client's request gets the reply with its id, which the server copies, while a pushed message waits its turn.
#[tokio::test]
async fn a_reply_comes_back_with_the_id_of_its_request() {
    let client = client(&serve().await);
    let prices = client.open_feed().await.unwrap();
    let mut ping = types::Ping::new();
    ping.reqid = Some(7);
    ping.sent_at = Some(1_700_000_000_000);
    let pong = prices.receive_ping(ping).await.unwrap();
    assert_eq!((pong.reqid, pong.sent_at), (Some(7), Some(1_700_000_000_000)));
    let pushed = prices.recv().await.unwrap().unwrap();
    assert_eq!(pushed, heartbeat().into());
}

/// One connection runs a request and `recv` at once: the request gets its reply while `recv` gets the heartbeat.
#[tokio::test]
async fn a_request_and_recv_run_at_once_on_one_connection() {
    let client = client(&serve().await);
    let prices = client.open_feed().await.unwrap();
    let mut ping = types::Ping::new();
    ping.reqid = Some(7);
    let (pong, pushed) = tokio::join!(prices.receive_ping(ping), prices.recv());
    assert_eq!(pong.unwrap().reqid, Some(7));
    assert_eq!(pushed.unwrap().unwrap(), heartbeat().into());
}

/// A request whose reply channel has two messages takes either as its reply.
#[tokio::test]
async fn a_reply_on_another_channel_is_one_of_its_messages() {
    let client = client(&serve().await);
    let prices = client.open_feed().await.unwrap();
    let mut subscribe = types::Subscribe::new();
    subscribe.reqid = Some(9);
    subscribe.products = Some(vec!["MUG-1".to_owned()]);
    let reply = prices.subscribe(subscribe).await.unwrap();
    let mut info = types::PriceInfo::new();
    info.reqid = Some(9);
    info.data = Some(std::collections::BTreeMap::from([("MUG-1".to_owned(), PRICE.into())]));
    assert_eq!(reply, info.into());
}

/// A branch of a checked union converts into it with `into`: the reply of `unsubscribe` is the success branch.
#[tokio::test]
async fn a_branch_of_a_checked_union_is_sent_as_it() {
    let client = client(&serve().await);
    let prices = client.open_feed().await.unwrap();
    let status = prices.unsubscribe(types::Unsubscribe::new()).await.unwrap();
    assert_eq!(status, types::SubscriptionStatusSuccess::new(1, "prices").into());
}

/// A handler that closes after its reply sends the reply first: the client reads the error status, then the close.
#[tokio::test]
async fn a_reply_goes_out_before_the_close_it_comes_with() {
    let (mut req, mut opening) = open("http://feed.example.com/".parse().unwrap(), http::Version::HTTP_11).unwrap();
    req.headers_mut().insert(http::header::HOST, http::HeaderValue::from_static("feed.example.com"));
    req.headers_mut().insert("x-feed-key", http::HeaderValue::from_static(KEY));
    let mut unsubscribe = types::Unsubscribe::new();
    unsubscribe.products = Some(vec![RETIRED.to_owned()]);
    *req.body_mut() = opening.frames().unwrap();
    let resp = tower::ServiceExt::oneshot(Server::new(Feed::default()).into_service(), req).await.unwrap();
    let (head, body) = resp.into_parts();
    let mut socket = opening.finish(&head, body.into_stream(), 1 << 16).unwrap().0;
    socket.send(Message::Text(serde_json::to_string(&unsubscribe).unwrap())).await.unwrap();
    let mut received = vec![];
    while let Some(Ok(Message::Text(text))) = socket.recv().await {
        received.push(text);
    }
    let [beat, reply] = received.as_slice() else { panic!("{received:?}") };
    assert_eq!(serde_json::from_str::<types::FeedServerMessage>(beat).unwrap(), heartbeat().into());
    let status = types::SubscriptionStatusError::new(format!("{RETIRED} is retired"));
    assert_eq!(serde_json::from_str::<types::SubscriptionStatus>(reply).unwrap(), status.into());
    assert_eq!(socket.close_frame().map(CloseFrame::code), Some(CloseCode::POLICY_VIOLATION));
}

/// An operation layer sees the handshake as a request of the socket's operation, so a limit per sender or a timeout
/// covers the connections too.
#[tokio::test]
async fn an_operation_layer_sees_the_handshake() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&seen);
    let record = tower::util::MapRequestLayer::new(move |req: api::OperationRequest<Feed>| {
        recorded.lock().unwrap().push(req.operation());
        req
    });
    let base = serve_service(Server::new(Feed::default()).operation_layer(record).into_service()).await;
    let prices = client(&base).open_feed().await.unwrap();
    prices.receive_ping(types::Ping::new()).await.unwrap();
    assert_eq!(*seen.lock().unwrap(), [ops::Operation::FeedSocket]);
}

/// A plain request to the address of the socket is checked as the handshake is, and then asks for the upgrade: only a
/// handshake opens the socket.
#[tokio::test]
async fn a_plain_request_to_the_socket_asks_for_the_upgrade() {
    let get = |key: Option<&'static str>| {
        let mut req = http::Request::get("http://feed.example.com/").body(Body::default()).unwrap();
        req.headers_mut().insert(http::header::HOST, http::HeaderValue::from_static("feed.example.com"));
        if let Some(key) = key {
            req.headers_mut().insert("x-feed-key", http::HeaderValue::from_static(key));
        }
        tower::ServiceExt::oneshot(Server::new(Feed::default()).into_service(), req)
    };
    assert_eq!(get(None).await.unwrap().status(), 401);
    let resp = get(Some(KEY)).await.unwrap();
    assert_eq!(resp.status(), 426);
    assert_eq!(resp.headers().get(http::header::UPGRADE).unwrap(), "websocket");
}

/// A token source is asked for the handshake of the socket each time it opens, also when it opens again after the
/// server went away. `recv` returns that the socket opened again before its first message.
#[tokio::test]
async fn a_token_source_signs_each_handshake() {
    let feed = Feed::default();
    feed.restarting.store(true, Ordering::SeqCst);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let source = {
        let asked = Arc::clone(&asked);
        move |operation: ops::Operation| {
            asked.lock().unwrap().push(operation);
            async { Ok(KEY.to_owned()) }
        }
    };
    let client = Client::new(&serve_feed(feed.clone()).await, ReqwestTransport::new())
        .unwrap()
        .with_key(Credential::source(source));
    let prices = client.open_feed().await.unwrap().max_retries(1);
    assert_eq!(prices.recv().await.unwrap().unwrap(), heartbeat().into());
    let reconnected = prices.recv().await.unwrap();
    assert!(matches!(reconnected, Err(ClientError::Reconnected(_))), "{reconnected:?}");
    assert_eq!(prices.recv().await.unwrap().unwrap(), heartbeat().into());
    assert_eq!(*asked.lock().unwrap(), [ops::Operation::FeedSocket, ops::Operation::FeedSocket]);
    assert_eq!(*feed.openers.lock().unwrap(), ["a service", "a service"]);
}

/// The client is a `Stream` of what `recv` returns: the pushed messages and, once the connection opens again, its
/// reconnect.
#[tokio::test]
async fn the_client_is_a_stream_of_what_recv_returns() {
    let feed = Feed::default();
    feed.restarting.store(true, Ordering::SeqCst);
    let client = Client::new(&serve_feed(feed).await, ReqwestTransport::new()).unwrap().with_key(KEY);
    let mut prices = client.open_feed().await.unwrap().max_retries(1);
    assert_eq!(prices.try_next().await.unwrap(), Some(heartbeat().into()));
    let reconnected = tokio::time::timeout(Duration::from_secs(5), prices.next()).await.unwrap().unwrap();
    assert!(matches!(reconnected, Err(ClientError::Reconnected(_))), "{reconnected:?}");
    assert_eq!(prices.next().await.unwrap().unwrap(), heartbeat().into());
}

/// Sends a handshake with the header `credential` to the generated router: the status of its answer.
async fn handshake(feed: Feed, credential: Option<(&'static str, &'static str)>) -> (u16, Option<String>) {
    let (mut req, _) = open("http://feed.example.com/".parse().unwrap(), http::Version::HTTP_11).unwrap();
    req.headers_mut().insert(http::header::HOST, http::HeaderValue::from_static("feed.example.com"));
    if let Some((name, value)) = credential {
        req.headers_mut().insert(name, http::HeaderValue::from_static(value));
    }
    let resp = tower::ServiceExt::oneshot(Server::new(feed).into_service(), req).await.unwrap();
    let challenge = resp.headers().get(http::header::WWW_AUTHENTICATE).map(|v| v.to_str().unwrap().to_owned());
    (resp.status().as_u16(), challenge)
}

/// A handshake without a valid credential gets 401 with the challenge of the token, one with a token that may not
/// read the prices 403, as a request to an operation does. The handshake method never runs.
#[tokio::test]
async fn a_handshake_is_checked_as_a_request() {
    let feed = Feed::default();
    let challenge = Some("Bearer".to_owned());
    assert_eq!(handshake(feed.clone(), None).await, (401, challenge.clone()));
    assert_eq!(handshake(feed.clone(), Some(("x-feed-key", "stolen"))).await, (401, challenge));
    assert_eq!(handshake(feed.clone(), Some(("authorization", "Bearer writer"))).await.0, 403);
    assert!(feed.openers.lock().unwrap().is_empty());
}

/// The handshake method gets who passed the `security`: each alternative is a variant of the socket's `Security`.
#[tokio::test]
async fn the_handshake_method_gets_who_opened_the_connection() {
    let feed = Feed::default();
    assert_eq!(handshake(feed.clone(), Some(("x-feed-key", KEY))).await.0, 101);
    assert_eq!(handshake(feed.clone(), Some(("authorization", "Bearer reader"))).await.0, 101);
    assert_eq!(*feed.openers.lock().unwrap(), ["a service", "reader"]);
}

/// The client signs the handshake with its credential, and without one it does not send the handshake.
#[tokio::test]
async fn the_client_signs_the_handshake() {
    let feed = Feed::default();
    let base = serve_feed(feed.clone()).await;
    let anonymous = Client::new(&base, ReqwestTransport::new()).unwrap();
    assert!(matches!(anonymous.open_feed().await, Err(ClientError::MissingCredentials(_))));
    let staff = Client::new(&base, ReqwestTransport::new()).unwrap().with_staff("reader");
    let prices = staff.open_feed().await.unwrap();
    prices.receive_ping(types::Ping::new()).await.unwrap();
    assert_eq!(*feed.openers.lock().unwrap(), ["reader"]);
}

/// Under hyper the HTTP body of a handshake is no frame of the socket: the server's body limit bounds it, and a body
/// past the limit gets `413` before any `101`.
#[tokio::test]
async fn the_body_limit_bounds_the_http_body_of_a_handshake() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let base = serve_service(Server::new(Feed::default()).max_body_bytes(1024).into_service()).await;
    let mut stream = tokio::net::TcpStream::connect(base.trim_start_matches("http://")).await.unwrap();
    let head = format!(
        "GET / HTTP/1.1\r\nHost: feed.example.com\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nX-Feed-Key: {KEY}\r\n\
         Transfer-Encoding: chunked\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    let chunk = format!("{:x}\r\n{}\r\n", 4096, "a".repeat(4096));
    for _ in 0..16 {
        if stream.write_all(chunk.as_bytes()).await.is_err() {
            break;
        }
    }
    let _ended = stream.write_all(b"0\r\n\r\n").await;
    let mut answer = vec![0; 64];
    let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut answer)).await.unwrap().unwrap();
    assert!(answer[..n].starts_with(b"HTTP/1.1 413"), "{}", String::from_utf8_lossy(&answer[..n]));
}

/// Runs each connection on tokio and tells `ended` once its task ends.
#[derive(Clone)]
struct Ending(Arc<tokio::sync::Notify>);

impl<F: Future<Output = ()> + Send + 'static> hyper::rt::Executor<F> for Ending {
    fn execute(&self, connection: F) {
        let ended = Arc::clone(&self.0);
        tokio::spawn(async move {
            connection.await;
            ended.notify_one();
        });
    }
}

/// Opens a socket over HTTP/1.1 to a feed that closes it at once. Returns the client's connection, its bytes read so far,
/// and what tells once the server's connection task ends.
async fn closing_feed() -> (tokio::net::TcpStream, Vec<u8>, Arc<tokio::sync::Notify>) {
    let feed = Feed::default();
    feed.restarting.store(true, Ordering::SeqCst);
    upgraded(Server::new(feed)).await
}

/// Opens a socket over HTTP/1.1 to `server`. Returns the client's connection, its bytes read so far, and what tells once
/// the server's connection task ends.
async fn upgraded(server: Server<Feed>) -> (tokio::net::TcpStream, Vec<u8>, Arc<tokio::sync::Notify>) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let service = server.into_service();
    let ended = Arc::new(tokio::sync::Notify::new());
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let executor = Ending(Arc::clone(&ended));
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let upgrades = Handoff::new(service, executor);
        let connection = hyper::server::conn::http1::Builder::new()
            .serve_connection(TokioIo::new(stream), TowerToHyperService::new(upgrades));
        let _closed = connection.with_upgrades().await;
    });
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let head = format!(
        "GET / HTTP/1.1\r\nHost: feed.example.com\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nX-Feed-Key: {KEY}\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut answer = vec![0; 1024];
    let n = stream.read(&mut answer).await.unwrap();
    answer.truncate(n);
    assert!(answer.starts_with(b"HTTP/1.1 101"), "{}", String::from_utf8_lossy(&answer));
    (stream, answer, ended)
}

/// A client that answers the server's close but keeps its side open: over HTTP/1.1 the server closes the connection
/// first (RFC 6455 section 7.1.1), with no wait.
#[tokio::test]
async fn a_connection_ends_once_its_close_is_answered() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let (mut stream, mut read, ended) = closing_feed().await;
    // The server's short frames up to its close frame, past the head of the `101`.
    let mut at = read.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    loop {
        while read.len() < at + 2 || read.len() < at + 2 + usize::from(read[at + 1]) {
            let mut more = [0; 256];
            let n = stream.read(&mut more).await.unwrap();
            assert!(n > 0, "the server ended before its close frame");
            read.extend_from_slice(&more[..n]);
        }
        if read[at] == 0x88 {
            break;
        }
        at += 2 + usize::from(read[at + 1]);
    }
    // A masked close frame with the code 1000 and a zero mask.
    stream.write_all(&[0x88, 0x82, 0, 0, 0, 0, 0x03, 0xE8]).await.unwrap();
    let waited = tokio::time::timeout(Duration::from_secs(2), ended.notified()).await;
    assert!(waited.is_ok(), "the connection waits for the client to end its side");
    drop(stream);
}

/// A client of a feed that answers the first request with `answer`, then pongs each ping with its `reqid`.
fn answering(answer: &'static str) -> Client {
    let feed = support::loopback(move |mut req: Request| async move {
        let accepted = match accept_socket(&mut req) {
            Ok(accepted) => accepted,
            Err(refused) => return refused,
        };
        accepted.open(1 << 16, Keepalive::never(), move |mut socket| async move {
            let _asked = socket.recv().await;
            let _sent = socket.send(Message::Text(answer.to_owned())).await;
            let _sent = socket.send(Message::Text(r#"{"event": "pong", "reqid": 7}"#.to_owned())).await;
            while socket.recv().await.is_some() {}
        })
    });
    Client::new("http://feed.example.com", feed).unwrap().with_key(KEY)
}

/// A message with the request's correlation ID that is no message of the channel fails the request at once.
#[tokio::test]
async fn an_undeclared_message_with_the_id_of_a_request_fails_it() {
    let prices = answering(r#"{"event": "refund", "reqid": 7}"#).open_feed().await.unwrap();
    let mut ping = types::Ping::new();
    ping.reqid = Some(7);
    let pong = tokio::time::timeout(Duration::from_secs(2), prices.receive_ping(ping)).await.unwrap();
    assert!(matches!(pong, Err(ClientError::Decode { .. })), "{pong:?}");
}

/// A message that the server sends on its own with the request's correlation ID waits for `recv`, and the reply still
/// comes.
#[tokio::test]
async fn a_pushed_message_with_the_id_of_a_request_waits_for_recv() {
    let prices = answering(r#"{"event": "storeStatus", "reqid": 7}"#).open_feed().await.unwrap();
    let mut ping = types::Ping::new();
    ping.reqid = Some(7);
    assert_eq!(prices.receive_ping(ping).await.unwrap().reqid, Some(7));
    let mut status = types::StoreStatus::new();
    status.event = Some(types::StoreStatusEvent);
    assert_eq!(prices.recv().await.unwrap().unwrap(), status.into());
}

/// The reply to another request with the request's correlation ID fails it at once: `recv` returns no reply.
#[tokio::test]
async fn a_reply_to_another_request_with_the_id_of_a_request_fails_it() {
    let prices = answering(r#"{"event": "priceInfo", "reqid": 7}"#).open_feed().await.unwrap();
    let mut ping = types::Ping::new();
    ping.reqid = Some(7);
    let pong = tokio::time::timeout(Duration::from_secs(2), prices.receive_ping(ping)).await.unwrap();
    assert!(matches!(pong, Err(ClientError::Decode { .. })), "{pong:?}");
}

/// `recv` returns only what the server sends on its own, so a `match` needs no arm for a reply: one that no request
/// waits for is an error.
#[tokio::test]
async fn recv_returns_no_reply() {
    let feed = support::loopback(|mut req: Request| async move {
        let accepted = match accept_socket(&mut req) {
            Ok(accepted) => accepted,
            Err(refused) => return refused,
        };
        accepted.open(1 << 16, Keepalive::never(), |mut socket| async move {
            let _sent = socket.send(Message::Text(r#"{"event": "pong", "reqid": 7}"#.to_owned())).await;
            let _sent = socket.send(Message::Text(r#"{"event": "heartbeat"}"#.to_owned())).await;
            while socket.recv().await.is_some() {}
        })
    });
    let prices = Client::new("http://feed.example.com", feed).unwrap().with_key(KEY).open_feed().await.unwrap();
    let stray = prices.recv().await.unwrap();
    assert!(matches!(stray, Err(ClientError::Decode { .. })), "{stray:?}");
    match prices.recv().await.unwrap().unwrap() {
        types::FeedServerMessage::Heartbeat(beat) => assert_eq!(*beat, heartbeat()),
        types::FeedServerMessage::StoreStatus(status) => panic!("{status:?}"),
    }
}

/// A pushed message decodes within the `max_pattern_time` of the client that opened its socket. Without the limit
/// the `batch` match takes seconds. The error is that of `storeStatus`, the message its `event` picks.
#[tokio::test]
async fn a_pushed_message_decodes_within_max_pattern_time() {
    let feed = support::loopback(|mut req: Request| async move {
        let accepted = match accept_socket(&mut req) {
            Ok(accepted) => accepted,
            Err(refused) => return refused,
        };
        accepted.open(1 << 16, Keepalive::never(), |mut socket| async move {
            let status = format!(r#"{{"event": "storeStatus", "batch": "{}"}}"#, "A".repeat(30));
            let _sent = socket.send(Message::Text(status)).await;
            while socket.recv().await.is_some() {}
        })
    });
    let client = Client::new("http://feed.example.com", feed).unwrap().with_key(KEY);
    let prices = client.max_pattern_time(Duration::from_millis(10)).open_feed().await.unwrap();
    let start = Instant::now();
    let pushed = prices.recv().await.unwrap();
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    let error = pushed.unwrap_err().to_string();
    assert!(error.contains("max_pattern_time"), "{error}");
}

/// A client that sends nothing after its handshake, not even the pong to a ping: the server pings it once it is quiet,
/// then ends the connection by its keepalive.
#[tokio::test]
async fn a_connection_ends_once_a_quiet_client_answers_no_ping() {
    use tokio::io::AsyncReadExt as _;
    const QUIET: Duration = Duration::from_millis(100);
    let server = Server::new(Feed::default()).keepalive(Keepalive::new(QUIET, QUIET));
    let (mut stream, mut read, ended) = upgraded(server).await;
    let waited = tokio::time::timeout(Duration::from_secs(5), ended.notified()).await;
    assert!(waited.is_ok(), "the connection waits for the quiet client for ever");
    stream.read_to_end(&mut read).await.unwrap();
    // An unmasked ping frame without a payload.
    assert!(read.windows(2).any(|frame| frame == [0x89, 0]), "the server sent no ping");
}

/// A client that closes its connection sends the close frame it was given: the server sees its code and reason.
#[tokio::test]
async fn the_client_closes_with_the_frame_it_was_given() {
    let seen = Arc::new(Mutex::new(None));
    let recorded = Arc::clone(&seen);
    let service = tower::service_fn(move |req: http::Request<Inbound<Incoming>>| {
        let recorded = Arc::clone(&recorded);
        async move {
            let answer = websocket::serve(req, 1 << 16, move |mut socket| async move {
                while socket.recv().await.is_some() {}
                *recorded.lock().unwrap() = Some(socket.close_frame().cloned());
            });
            Ok::<_, Infallible>(answer.unwrap_or_else(|refused| refused.response()))
        }
    });
    let prices = client(&serve_service(service).await).open_feed().await.unwrap();
    let frame = CloseFrame::new(CloseCode::NORMAL_CLOSURE, "the shop closed for the night");
    prices.close(frame.clone()).await.unwrap();
    let closed = async {
        loop {
            let recorded = seen.lock().unwrap().clone();
            if let Some(closed) = recorded {
                return closed;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    assert_eq!(tokio::time::timeout(Duration::from_secs(5), closed).await.unwrap(), Some(frame));
}

mod slow {
    use super::closing_feed;
    use std::time::Duration;

    /// The server closes the socket and a client never answers it nor ends its side: the session stops waiting for the
    /// answer 5 seconds after its close, and the server closes the connection.
    #[tokio::test]
    async fn a_connection_ends_after_its_close_though_the_peer_stays() {
        let (stream, _, ended) = closing_feed().await;
        let waited = tokio::time::timeout(Duration::from_secs(10), ended.notified()).await;
        assert!(waited.is_ok(), "the connection waits for the peer for ever");
        drop(stream);
    }
}
