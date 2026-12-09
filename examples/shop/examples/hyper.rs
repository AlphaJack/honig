//! Both APIs of the shop served by hyper alone: no router, one runtime per core, each with a listener of its own on
//! the same port. Then the generated clients send one request to each API over the network.

use std::net::SocketAddr;
use std::sync::Arc;

use futures_util::future::Either;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper_util::rt::TokioIo;
use hyper_util::service::TowerToHyperService;
use shop::Shop;
use shop::api::{internal, public};
use tower::ServiceExt as _;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let shop = Arc::new(Shop::default());
    let public = public::Server::new(Arc::clone(&shop)).into_service();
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
    for listener in listeners {
        let service = service.clone();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
            runtime.block_on(accept(listener, service))
        });
    }

    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let base = format!("http://{addr}");
        let staff = internal::Client::new(format!("{base}/api/internal/v1"), honig::ReqwestTransport::new())?
            .with_bearer(shop::TOKEN);
        let jar = internal::types::JarRequest::new("Acacia honey");
        let created = staff.create_product(internal::operations::create_product::Params::new(jar.into())).await?;
        println!("internal: created {}", created.into_result()?.name());
        let shopper = public::Client::new(format!("{base}/api/v1"), honig::ReqwestTransport::new())?;
        let products = shopper.list_products().await?.into_result()?;
        println!("public:   {} product, {}", products.len(), products[0].name());
        Ok(())
    })
}

/// A listener on `addr` that other sockets may bind too (`SO_REUSEPORT`).
fn listener(addr: SocketAddr) -> std::io::Result<std::net::TcpListener> {
    let socket = socket2::Socket::new(socket2::Domain::for_address(addr), socket2::Type::STREAM, None)?;
    socket.set_reuse_port(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&addr.into())?;
    socket.listen(1024)?;
    Ok(socket.into())
}

/// Serves each connection of `listener` on the runtime of this thread, with one HTTP/1 builder for all of them.
async fn accept<S>(listener: std::net::TcpListener, service: S) -> std::io::Result<()>
where
    S: tower::Service<honig::http::Request<Incoming>, Response = honig::Response> + Clone + Send + 'static,
    S::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    S::Future: Send + 'static,
{
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let mut builder = http1::Builder::new();
    builder.pipeline_flush(true).writev(false);
    loop {
        let Ok((stream, _)) = listener.accept().await else { continue };
        let connection = builder.serve_connection(TokioIo::new(stream), TowerToHyperService::new(service.clone()));
        tokio::spawn(connection);
    }
}
