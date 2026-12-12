//! What the examples share: a plain HTTP request, its answer on one line, and a router served on a free local port.

use std::net::SocketAddr;

use honig::Body;
use honig::http::{Error, Method, Request, Response};
use http_body_util::BodyExt as _;

/// A request with these headers and this body.
pub fn request(
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
    body: &'static str,
) -> Result<Request<Body>, Error> {
    let mut request = Request::builder().method(method).uri(path).header("host", "localhost");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.body(Body::new(body))
}

/// The status, the media type, the `Allow` and `Retry-After` headers if any and the body of an answer, on one line.
pub async fn shown<B: http_body::Body>(answer: Response<B>) -> Result<String, B::Error> {
    let (head, body) = answer.into_parts();
    let body = body.collect().await?.to_bytes();
    let header = |name| head.headers.get(name).and_then(|value| value.to_str().ok());
    let parts = [
        Some(head.status.as_u16().to_string()),
        header("content-type").map(str::to_owned),
        header("allow").map(|allow| format!("(Allow: {allow})")),
        header("retry-after").map(|after| format!("(Retry-After: {after})")),
        Some(String::from_utf8_lossy(&body).trim_end().replace('\n', " | ")),
    ];
    Ok(parts.into_iter().flatten().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" "))
}

/// Serves `router` on a free port of the loopback address in a task of its own, and returns that address.
pub async fn serve(router: axum::Router) -> std::io::Result<SocketAddr> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(axum::serve(listener, router).into_future());
    Ok(addr)
}
