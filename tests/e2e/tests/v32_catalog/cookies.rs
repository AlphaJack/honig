//! The page "Deploy" of the book: a web app on another site that signs in with the session cookie.

use honig::Body;
use honig::http::{HeaderName, HeaderValue, Method, Request, Response, header};

use tower::{Layer as _, ServiceExt as _};

use super::{Shop, api};

// ANCHOR: cors
/// The API for the web app at `https://app.example.com`. A browser sends the session cookie to another site only when
/// the answer allows credentials, and then only for an origin that the answer repeats: `*` does not count.
fn for_the_web_app()
-> impl tower::Service<Request<Body>, Response = Response<impl http_body::Body>, Error = std::convert::Infallible> {
    tower_http::cors::CorsLayer::new()
        .allow_origin([HeaderValue::from_static("https://app.example.com")])
        .allow_credentials(true)
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
        .allow_headers([header::CONTENT_TYPE, HeaderName::from_static("x-csrf-token")])
        .layer(api::Server::new(Shop::default()).into_service())
}
// ANCHOR_END: cors

/// A preflight of `POST /products` from `origin`.
fn preflight(origin: &'static str) -> Request<Body> {
    Request::options("/api/internal/v1/products")
        .header(header::ORIGIN, origin)
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .body(Body::default())
        .unwrap()
}

#[tokio::test]
async fn only_the_listed_origin_may_send_the_session_cookie() {
    let allowed = for_the_web_app().oneshot(preflight("https://app.example.com")).await.unwrap();
    assert_eq!(allowed.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "https://app.example.com");
    assert_eq!(allowed.headers()[header::ACCESS_CONTROL_ALLOW_CREDENTIALS], "true");
    let other = for_the_web_app().oneshot(preflight("https://elsewhere.example.com")).await.unwrap();
    assert!(other.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());
}
