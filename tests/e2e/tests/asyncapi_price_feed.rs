//! Hand-written checks for the `price-feed` fixture: channels at one address over one connection, replies on other
//! channels and messages the server pushes. Its handshake asks for a key or a staff token.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use e2e::asyncapi_price_feed::api::{self, Client, Server, operations as ops, server, types};
use honig::websocket::{CloseCode, CloseFrame, HyperUpgrades, Inbound, Reconnect, SocketError, open};
use honig::{Body, ClientError, Credential, Granted, Request, ReqwestTransport};
use hyper::body::Incoming;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::service::TowerToHyperService;
use std::convert::Infallible;

/// The key of a service.
const KEY: &str = "service-key";

/// Records who opened each connection. With `restarting` the first connection goes away, as on a deploy.
#[derive(Clone, Default)]
struct Feed {
    openers: Arc<Mutex<Vec<String>>>,
    restarting: Arc<AtomicBool>,
}

impl server::Api for Feed {
    type Key = ();
    type Staff = String;
    type PingSocket = Prices;

    async fn verify_key(&self, credential: &str, _: &Request) -> Result<Option<()>, api::ApiError> {
        Ok((credential == KEY).then_some(()))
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

    async fn ping_socket(
        &self,
        _: &http::request::Parts,
        security: ops::ping_socket::Security<Self>,
    ) -> Result<Prices, api::ApiError> {
        let opener = match security {
            ops::ping_socket::Security::Key(()) => "a service".to_owned(),
            ops::ping_socket::Security::Staff(name) => name,
        };
        self.openers.lock().unwrap().push(opener);
        Ok(Prices { going_away: self.restarting.swap(false, Ordering::SeqCst) })
    }
}

/// The prices of one connection: it closes with `1001` after its heartbeat when the server goes away.
struct Prices {
    going_away: bool,
}

fn heartbeat() -> types::Heartbeat {
    let mut beat = types::Heartbeat::new();
    beat.event = Some(types::HeartbeatEvent);
    beat
}

impl server::PingSocket for Prices {
    async fn open(&mut self, mut sender: server::PingSender) -> Result<(), CloseFrame> {
        let closed = |e: SocketError| CloseFrame { code: CloseCode::INTERNAL, reason: e.to_string() };
        sender.send(heartbeat()).await.map_err(closed)?;
        if self.going_away {
            return Err(CloseFrame { code: CloseCode::GOING_AWAY, reason: "restarting".to_owned() });
        }
        Ok(())
    }

    async fn receive_ping(&mut self, _: types::Ping) -> Result<types::Pong, CloseFrame> {
        Ok(types::Pong::new())
    }

    async fn subscribe(&mut self, _: types::Subscribe) -> Result<types::SubscribeReply, CloseFrame> {
        Ok(types::PriceInfo::new().into())
    }

    async fn unsubscribe(&mut self, _: types::Unsubscribe) -> Result<types::SubscriptionStatus, CloseFrame> {
        Ok(types::SubscriptionStatusSuccess::new(1, "prices").into())
    }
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
            let upgrades = HyperUpgrades::new(service.clone(), TokioExecutor::new());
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
    let mut prices = client.open_ping().await.unwrap();
    let mut ping = types::Ping::new();
    ping.reqid = Some(7);
    let pong = prices.ping(&ping).await.unwrap();
    assert_eq!(pong.reqid, Some(7));
    let pushed = prices.recv().await.unwrap().unwrap();
    assert_eq!(pushed, heartbeat().into());
}

/// A request whose reply channel has two messages takes either as its reply.
#[tokio::test]
async fn a_reply_on_another_channel_is_one_of_its_messages() {
    let client = client(&serve().await);
    let mut prices = client.open_ping().await.unwrap();
    let mut subscribe = types::Subscribe::new();
    subscribe.reqid = Some(9);
    let reply = prices.subscribe(&subscribe).await.unwrap();
    let mut info = types::PriceInfo::new();
    info.reqid = Some(9);
    assert_eq!(reply, info.into());
}

/// A branch of a checked union converts into it with `into`: the reply of `unsubscribe` is the success branch.
#[tokio::test]
async fn a_branch_of_a_checked_union_is_sent_as_it() {
    let client = client(&serve().await);
    let mut prices = client.open_ping().await.unwrap();
    let status = prices.unsubscribe(&types::Unsubscribe::new()).await.unwrap();
    assert_eq!(status, types::SubscriptionStatusSuccess::new(1, "prices").into());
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
    let mut prices = client(&base).open_ping().await.unwrap();
    prices.ping(&types::Ping::new()).await.unwrap();
    assert_eq!(*seen.lock().unwrap(), [ops::Operation::PingSocket]);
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
/// server went away.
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
    let mut prices = client.open_ping().await.unwrap();
    prices.set_reconnect(Reconnect::default().retry(Duration::from_millis(10)));
    assert_eq!(prices.recv().await.unwrap().unwrap(), heartbeat().into());
    assert_eq!(prices.recv().await.unwrap().unwrap(), heartbeat().into());
    assert_eq!(*asked.lock().unwrap(), [ops::Operation::PingSocket, ops::Operation::PingSocket]);
    assert_eq!(*feed.openers.lock().unwrap(), ["a service", "a service"]);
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
    assert!(matches!(anonymous.open_ping().await, Err(ClientError::MissingCredentials(_))));
    let staff = Client::new(&base, ReqwestTransport::new()).unwrap().with_staff("reader");
    let mut prices = staff.open_ping().await.unwrap();
    prices.ping(&types::Ping::new()).await.unwrap();
    assert_eq!(*feed.openers.lock().unwrap(), ["reader"]);
}
