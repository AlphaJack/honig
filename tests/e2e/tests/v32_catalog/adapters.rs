//! Adapters: the server under hyper without axum, a blocking ureq client, an in-memory client for tests and a
//! transport of your own.

use assert_matches::assert_matches;
use honig::ReqwestMiddlewareTransport;
use honig::ReqwestTransport;
use honig::UreqTransport;
use honig::http::{HeaderValue, StatusCode};
use hyper_util::service::TowerToHyperService;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use tower::ServiceExt as _;

use shop::api::internal::{self as api, operations as ops, types};

use super::{Shop, honey};

// ANCHOR: hyper
/// Serves `service` until `shutdown` completes, then lets the open connections finish. `auto` speaks HTTP/1.1 and
/// HTTP/2 on one port: a proxy or client that sends HTTP/2 needs no second listener. Each request carries the address
/// of its client, where `honig::peer` finds it.
async fn serve_with_hyper<S>(
    listener: tokio::net::TcpListener,
    service: S,
    shutdown: impl Future<Output = ()>,
) -> std::io::Result<()>
where
    S: tower::Service<http::Request<hyper::body::Incoming>, Response = api::Response, Error = Infallible>,
    S: Clone + Send + 'static,
    S::Future: Send,
{
    let builder = hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new());
    let graceful = hyper_util::server::graceful::GracefulShutdown::new();
    let mut shutdown = std::pin::pin!(shutdown);
    loop {
        let (stream, addr) = tokio::select! {
            accepted = listener.accept() => accepted?,
            () = &mut shutdown => break,
        };
        let service = service.clone().map_request(move |mut req: http::Request<_>| {
            req.extensions_mut().insert(addr);
            req
        });
        let io = hyper_util::rt::TokioIo::new(stream);
        let connection = builder.serve_connection_with_upgrades(io, TowerToHyperService::new(service));
        let connection = graceful.watch(connection.into_owned());
        tokio::spawn(async move {
            if let Err(error) = connection.await {
                tracing::warn!(%error, "connection failed");
            }
        });
    }
    graceful.shutdown().await;
    Ok(())
}
// ANCHOR_END: hyper

// ANCHOR: ureq
/// The blocking client. `block_on` returns once the response is received with no async runtime.
fn list_products(base_url: &str) -> Result<ops::list_products::Response, api::ClientError> {
    let client = api::Client::new(UreqTransport::new(base_url)?).with_bearer("secret");
    honig::block_on(client.list_products(ops::list_products::Params::new()))
}
// ANCHOR_END: ureq

#[tokio::test]
async fn hyper_serves_the_catalog_and_ureq_calls_it() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/api/internal/v1", listener.local_addr().unwrap());
    let service = api::Server::new(Shop::default()).into_service();
    tokio::spawn(serve_with_hyper(listener, service, std::future::pending()));
    let listed = tokio::task::spawn_blocking(move || list_products(&base_url)).await.unwrap().unwrap();
    assert_eq!(listed, ops::list_products::Response::Ok { body: vec![], x_next: None });
}

/// A server on a free port whose requests record what `honig::peer` returns. `stop` starts its shutdown.
async fn hyper_server(
    stop: tokio::sync::oneshot::Receiver<()>,
) -> (std::net::SocketAddr, Arc<Mutex<Vec<Option<std::net::SocketAddr>>>>, tokio::task::JoinHandle<std::io::Result<()>>)
{
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let peers = Arc::new(Mutex::new(vec![]));
    let seen = Arc::clone(&peers);
    let service = api::Server::new(Shop::default()).into_service().map_request(move |req: http::Request<_>| {
        seen.lock().unwrap().push(honig::peer(req.extensions()));
        req
    });
    let shutdown = async move { stop.await.unwrap_or_default() };
    (addr, peers, tokio::spawn(serve_with_hyper(listener, service, shutdown)))
}

/// A `GET /v1/products` over HTTP/2 with prior knowledge, as a client that knows the server speaks it sends it.
async fn list_over_http2(addr: std::net::SocketAddr) -> http::Response<hyper::body::Incoming> {
    let stream = hyper_util::rt::TokioIo::new(tokio::net::TcpStream::connect(addr).await.unwrap());
    let (mut sender, connection) =
        hyper::client::conn::http2::handshake(hyper_util::rt::TokioExecutor::new(), stream).await.unwrap();
    tokio::spawn(connection);
    let req = http::Request::get(format!("http://{addr}/api/internal/v1/products"))
        .header("authorization", "Bearer secret")
        .body(http_body_util::Empty::<bytes::Bytes>::new())
        .unwrap();
    sender.send_request(req).await.unwrap()
}

#[tokio::test]
async fn hyper_serves_http2_and_keeps_the_client_address() {
    let (_stop, stop) = tokio::sync::oneshot::channel();
    let (addr, peers, _server) = hyper_server(stop).await;
    let resp = list_over_http2(addr).await;
    assert_eq!((resp.status(), resp.version()), (StatusCode::OK, http::Version::HTTP_2));
    let peers = peers.lock().unwrap();
    assert_matches!(peers.as_slice(), [Some(peer)] if peer.ip() == addr.ip() && peer.port() != addr.port());
}

#[tokio::test]
async fn a_request_in_flight_at_shutdown_gets_its_answer() {
    use http_body_util::BodyExt as _;
    let (stop_tx, stop) = tokio::sync::oneshot::channel();
    let (addr, _, server) = hyper_server(stop).await;
    let resp = list_over_http2(addr).await;
    stop_tx.send(()).unwrap();
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&body[..], b"[]");
    server.await.unwrap().unwrap();
    assert!(tokio::net::TcpStream::connect(addr).await.is_err(), "the listener is closed");
}

// ANCHOR: retry
/// A client that keeps an in-memory HTTP cache and revalidates with `If-None-Match`. It retries transient failures
/// (a lost connection, 5xx, 429) of idempotent requests with exponential backoff. It is a `reqwest-middleware` stack
/// sent through `ReqwestMiddlewareTransport`.
fn retrying(base_url: &str) -> Result<api::Client, api::ClientError> {
    use http_cache_reqwest::{Cache, CacheMode, HttpCache, HttpCacheOptions, MokaManager};
    let policy = reqwest_retry::policies::ExponentialBackoff::builder().build_with_max_retries(3);
    let cache =
        HttpCache { mode: CacheMode::Default, manager: MokaManager::default(), options: HttpCacheOptions::default() };
    let stack = reqwest_middleware::ClientBuilder::new(reqwest::Client::new())
        .with(Cache(cache))
        .with(honig::IdempotentOnly(reqwest_retry::RetryTransientMiddleware::new_with_policy(policy)))
        .build();
    let transport = ReqwestMiddlewareTransport::with_client(stack, base_url)?;
    Ok(api::Client::new(transport).with_bearer("secret"))
}
// ANCHOR_END: retry

#[tokio::test]
async fn the_client_retries_until_the_server_answers() {
    let failures = Arc::new(std::sync::atomic::AtomicU32::new(1));
    let router = axum::Router::new().fallback_service(
        api::Server::new(Shop::default())
            .operation_layer(tower::filter::FilterLayer::new(move |req: api::Request| {
                let fail = failures.fetch_sub(1, std::sync::atomic::Ordering::Relaxed) > 0;
                if fail {
                    Err(api::ApiError::new(StatusCode::SERVICE_UNAVAILABLE, &types::Error::new("starting up")))
                } else {
                    Ok(req)
                }
            }))
            .into_service(),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/api/internal/v1", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });
    let listed = retrying(&base_url).unwrap().list_products(ops::list_products::Params::new()).await.unwrap();
    assert_eq!(listed, ops::list_products::Response::Ok { body: vec![], x_next: None });
}

#[tokio::test]
async fn the_client_sends_a_failed_post_once() {
    let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let seen = Arc::clone(&calls);
    let router = axum::Router::new().fallback_service(
        api::Server::new(Shop::default())
            .operation_layer(tower::filter::FilterLayer::new(move |_: api::Request| {
                seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Err::<api::Request, _>(api::ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    &types::Error::new("starting up"),
                ))
            }))
            .into_service(),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/api/internal/v1", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });
    let created = retrying(&base_url).unwrap().create_product(ops::create_product::Params::new(honey())).await.unwrap();
    assert_matches!(
        created,
        ops::create_product::Response::Default { status: ops::create_product::DefaultStatus::ServiceUnavailable, .. }
    );
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1, "a POST is not idempotent: no retry");
}

// ANCHOR: loopback
/// A client wired straight to the server with no socket.
fn in_memory_client() -> api::Client {
    let service = api::Server::new(Shop::default()).into_service();
    api::Client::new(service).with_bearer("secret")
}

#[tokio::test]
async fn a_product_is_created_read_back_and_deleted() {
    let client = in_memory_client();
    let honey = types::ProductRequest::Jar(types::JarRequest::new("Acacia honey"));
    let created = client.create_product(ops::create_product::Params::new(honey)).await.unwrap();
    let ops::create_product::Response::Created(created) = created else { panic!("not created: {created:?}") };
    let id = created.id();
    let found = client.get_product(ops::get_product::Params::new(id)).await.unwrap();
    assert_eq!(found, ops::get_product::Response::Ok { body: created, etag: Some(format!("\"{id}\"")) });
    let deleted = client.delete_product(ops::delete_product::Params::new(id)).await.unwrap();
    assert_eq!(deleted, ops::delete_product::Response::NoContent);
    let gone = client.get_product(ops::get_product::Params::new(id)).await.unwrap();
    assert!(matches!(gone, ops::get_product::Response::NotFound(_)), "still there: {gone:?}");
}
// ANCHOR_END: loopback

/// The error of `into_result` keeps the body that the server sent: its message reaches the caller through `?`.
#[tokio::test]
async fn the_error_of_a_missing_product_says_the_message_of_the_server() {
    let product = async {
        let product = in_memory_client().get_product(ops::get_product::Params::new(7)).await?.into_result()?;
        Ok::<_, Box<dyn std::error::Error>>(product)
    };
    let error = product.await.unwrap_err();
    assert_eq!(error.to_string(), r#"status 404 (NotFound): {"message":"no such product"}"#);
}

// ANCHOR: client
/// The client of the catalog. Its requests give up after ten seconds, say which program sends them and carry a request
/// ID. An error here is one of the setup, such as a malformed `base_url`, and not one of a call.
fn client(base_url: &str) -> Result<api::Client, Box<dyn std::error::Error>> {
    let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(10)).user_agent("shop-cli").build()?;
    let transport =
        tower::ServiceBuilder::new().layer(request_id()).service(ReqwestTransport::with_client(http, base_url)?);
    Ok(api::Client::new(transport).with_bearer("secret"))
}
// ANCHOR_END: client

// ANCHOR: request-id
/// A transport is any tower `Service`, so tower's layers wrap one. This one adds a request ID to every request.
fn request_id() -> tower::util::MapRequestLayer<fn(api::Request) -> api::Request> {
    tower::util::MapRequestLayer::new(|mut req: api::Request| {
        req.headers_mut().insert("x-request-id", HeaderValue::from_static("req-1"));
        req
    })
}
// ANCHOR_END: request-id

#[tokio::test]
async fn the_client_sends_its_request_id() -> Result<(), Box<dyn std::error::Error>> {
    let seen = Arc::new(Mutex::new(None));
    let record = Arc::clone(&seen);
    let service = api::Server::new(Shop::default())
        .operation_layer(tower::util::MapRequestLayer::new(move |req: api::Request| {
            *record.lock().unwrap() = req.headers().get("x-request-id").cloned();
            req
        }))
        .into_service();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/api/internal/v1", listener.local_addr().unwrap());
    let router = axum::Router::new().fallback_service(service);
    tokio::spawn(async move { axum::serve(listener, router).await });
    // ANCHOR: client-call
    let found = client(&base_url)?.get_product(ops::get_product::Params::new(0)).await?;
    assert_matches!(found, ops::get_product::Response::NotFound(_));
    assert_eq!(*seen.lock().unwrap(), Some(HeaderValue::from_static("req-1")), "the server sees the request ID");
    // ANCHOR_END: client-call
    Ok(())
}
