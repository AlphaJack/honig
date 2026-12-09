//! One error format per API, whether a handler or the server answers. The internal API of the shop declares its own
//! `{message}` body, the public API answers refusals as RFC 9457 problem details. We send both the same mistakes.

use honig::Body;
use honig::http::{Error, Method, Request};
use shop::Shop;
use shop::api::{internal, public};
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Error> {
    let shop = Arc::new(Shop::default());
    let internal = internal::Server::new(Arc::clone(&shop)).into_service();
    let public = public::Server::new(shop).into_service();
    let staff = format!("Bearer {}", shop::TOKEN);
    let auth = [("authorization", staff.as_str())];

    // A handler refuses a cursor that it never sent: `Err(api::ApiError::new(400, &types::Error::new(..)))`.
    let cursor = request(Method::GET, "/products?cursor=abc", &auth)?;
    println!("internal, unknown cursor:  {}", shown(internal.handle(cursor)).await);
    // The server refuses a method that the path does not have, in the format of `error_response`.
    let patch = request(Method::PATCH, "/products", &auth)?;
    println!("internal, PATCH /products: {}", shown(internal.handle(patch)).await);

    // The public API keeps the default problem body: each invalid value has a pointer into the request.
    println!("public, product ID abc:    {}", shown(public.handle(request(Method::GET, "/products/abc", &[])?)).await);
    println!("public, PATCH /products:   {}", shown(public.handle(request(Method::PATCH, "/products", &[])?)).await);
    // A response that the operation declares is no error of the server: the handler returns its variant.
    println!("public, no product 99:     {}", shown(public.handle(request(Method::GET, "/products/99", &[])?)).await);
    Ok(())
}

/// A request without a body.
fn request(method: Method, path: &str, headers: &[(&str, &str)]) -> Result<Request<Body>, Error> {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.body(Body::new(""))
}

/// The status, the media type, the `Allow` header if any and the body of an answer.
async fn shown(answer: impl Future<Output = honig::Response>) -> String {
    let answer = answer.await;
    let header = |name| answer.headers().get(name).and_then(|value| value.to_str().ok()).unwrap_or_default();
    let allow = if header("allow").is_empty() { String::new() } else { format!(" (Allow: {})", header("allow")) };
    let body = String::from_utf8_lossy(answer.body().bytes());
    format!("{} {}{allow} {body}", answer.status().as_u16(), header("content-type"))
}
