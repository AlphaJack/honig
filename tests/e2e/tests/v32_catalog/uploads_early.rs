//! The page "Deploy" of the book: a client that waits with `Expect: 100-continue` learns of a refusal before it sends
//! the body.

use honig::Body;
use honig::http::Request;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::{Shop, api};

/// Sends the head of a photo upload of `len` bytes with `Expect: 100-continue` and returns the first line of the
/// answer, read before any byte of the body goes out.
async fn first_line(authorization: &str, len: usize, limit: usize) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let service = api::Server::new(Shop::default()).max_body_bytes(limit).into_service();
    let add = Request::post("/api/internal/v1/products")
        .header("authorization", "Bearer secret")
        .header("content-type", "application/json")
        .body(Body::from(br#"{"kind": "jar", "name": "Acacia honey"}"#.to_vec()))
        .unwrap();
    assert_eq!(service.handle(add).await.status(), 201);
    let router = axum::Router::new().nest_service("/api/internal/v1", service);
    tokio::spawn(async move { axum::serve(listener, router).await });
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let head = format!(
        "PUT /api/internal/v1/products/0/photo HTTP/1.1\r\nhost: shop\r\n{authorization}content-type: image/png\r\n\
         content-length: {len}\r\nexpect: 100-continue\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut answer = vec![0; 64];
    let n = tokio::time::timeout(std::time::Duration::from_secs(5), stream.read(&mut answer)).await.unwrap().unwrap();
    String::from_utf8_lossy(&answer[..n]).lines().next().unwrap_or_default().to_owned()
}

#[tokio::test]
async fn a_refusal_arrives_before_the_body() {
    assert_eq!(first_line("", 10, 1024).await, "HTTP/1.1 401 Unauthorized");
    let staff = "authorization: Bearer secret\r\n";
    assert_eq!(first_line(staff, 1_000_000, 1024).await, "HTTP/1.1 413 Payload Too Large");
    assert_eq!(first_line(staff, 10, 1024).await, "HTTP/1.1 100 Continue");
}
