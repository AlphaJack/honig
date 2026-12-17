//! Both APIs of the shop served by hyper alone: no router, one runtime per core, each with a listener of its own on
//! the same port. Then the generated clients send one request to each API and one question over the support chat's
//! WebSocket, and the servers stop.

// ANCHOR: main
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::Either;
use honig::websocket::HyperUpgrades;
use hyper::body::Incoming;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto;
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use shop::api::{internal, public};
use shop::{AccountId, Shop};
use tokio::io::AsyncWriteExt as _;
use tokio_io_timeout::TimeoutStream;
use tower::ServiceExt as _;

/// How long a write may wait before its connection closes.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let shop = Arc::new(Shop::default().with_session("s-ann", "c-ann", AccountId(0)));
    // After `101 Switching Protocols` hyper hands over the connection: `HyperUpgrades` gives its bytes to the socket.
    let public = HyperUpgrades::new(public::Server::new(Arc::clone(&shop)).into_service(), TokioExecutor::new());
    let internal = internal::Server::new(shop).into_service();
    // One service picks the API by the prefix of the path. Each server accepts the path with its base path.
    let service = tower::service_fn(move |request: honig::http::Request<Incoming>| {
        if request.uri().path().starts_with("/api/internal/") {
            Either::Left(internal.clone().oneshot(request))
        } else {
            Either::Right(public.clone().oneshot(request))
        }
    });

    // The first listener takes a free port, and the others share it: the kernel spreads the connections over them.
    let first = listener("127.0.0.1:0".parse()?)?;
    let addr = first.local_addr()?;
    let mut listeners = vec![first];
    for _ in 1..std::thread::available_parallelism()?.get() {
        listeners.push(listener(addr)?);
    }
    // Dropping `stop` ends every accept loop.
    let (stop, stopped) = tokio::sync::watch::channel(());
    let mut servers = vec![];
    for listener in listeners {
        let service = service.clone();
        let mut stopped = stopped.clone();
        servers.push(std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().max_blocking_threads(4).enable_all().build()?;
            runtime.block_on(accept(listener, service, async move { stopped.changed().await.unwrap_or_default() }))
        }));
    }

    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let base = format!("http://{addr}");
        let staff = internal::Client::new(format!("{base}/api/internal/v1"), honig::ReqwestTransport::new())?
            .with_bearer(shop::TOKEN);
        let jar = internal::types::JarRequest::new("Acacia honey");
        let created = staff.create_product(jar).await?;
        println!("internal: created {}", created.into_result()?.name());
        let shopper = public::Client::new(format!("{base}/api/v1"), honig::ReqwestTransport::new())?;
        let products = shopper.list_products().await?.into_result()?;
        println!("public:   {} product, {}", products.len(), products[0].name());
        let mut chat = shopper.with_session("s-ann".to_owned()).open_support().await?;
        let question = public::types::Question::builder().text("Is the acacia honey raw?").build()?;
        let received = chat.ask_question(&question).await?;
        println!("support:  question {} received", received.id);
        // A client that sends requests and never reads the answers: once the server's writes wait, it closes.
        let mut stalled = tokio::net::TcpStream::connect(addr).await?;
        let requests = b"GET /api/v1/products HTTP/1.1\r\nHost: shop\r\n\r\n".repeat(1024);
        let reset =
            tokio::time::timeout(WRITE_TIMEOUT * 4, async { while stalled.write_all(&requests).await.is_ok() {} });
        reset.await.map_err(|elapsed| format!("a client that never reads stayed connected: {elapsed}"))?;
        println!("closed:   a client that never reads");
        Ok::<_, Box<dyn std::error::Error>>(())
    })?;
    drop(stop);
    for server in servers {
        server.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))?;
    }
    println!("stopped:  every connection finished");
    Ok(())
}

/// A listener on `addr` that other sockets may bind too (`SO_REUSEPORT`).
fn listener(addr: SocketAddr) -> std::io::Result<std::net::TcpListener> {
    let socket = socket2::Socket::new(socket2::Domain::for_address(addr), socket2::Type::STREAM, None)?;
    socket.set_reuse_port(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&addr.into())?;
    socket.listen(4096)?;
    Ok(socket.into())
}
// ANCHOR_END: main

// ANCHOR: accept
/// Serves each connection of `listener` on the runtime of this thread until `shutdown` completes, then lets the open
/// connections finish. `auto` speaks HTTP/1.1 and HTTP/2 on one port, and one builder serves every connection. Each
/// request carries the address of its client, where `honig::client_addr` finds it.
async fn accept<S>(
    listener: std::net::TcpListener,
    service: S,
    shutdown: impl Future<Output = ()>,
) -> std::io::Result<()>
where
    S: tower::Service<honig::http::Request<Incoming>, Response = honig::Response> + Clone + Send + 'static,
    S::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    S::Future: Send + 'static,
{
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let mut builder = auto::Builder::new(TokioExecutor::new());
    builder.http1().max_buf_size(16 * 1024);
    let graceful = GracefulShutdown::new();
    let mut shutdown = std::pin::pin!(shutdown);
    loop {
        let (stream, addr) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                // Such as too many open files: accept again once a connection may have closed.
                Err(error) => {
                    tracing::warn!(%error, "accept failed");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            },
            () = &mut shutdown => break,
        };
        // Sends a small response at once instead of holding it until the client acknowledges the one before.
        if let Err(error) = stream.set_nodelay(true) {
            tracing::warn!(%error, "TCP_NODELAY failed");
        }
        // A client that stops reading would otherwise keep its unsent answers and unread requests in memory.
        let mut stream = TimeoutStream::new(stream);
        stream.set_write_timeout(Some(WRITE_TIMEOUT));
        let stream = Box::pin(stream);
        let service = service.clone().map_request(move |mut request: honig::http::Request<Incoming>| {
            request.extensions_mut().insert(addr);
            request
        });
        let connection =
            builder.serve_connection_with_upgrades(TokioIo::new(stream), TowerToHyperService::new(service));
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
// ANCHOR_END: accept
