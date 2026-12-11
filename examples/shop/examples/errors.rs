//! One error format per API, whether a handler or the server answers. The internal API of the shop declares its own
//! `{message}` body, the public API answers refusals as RFC 9457 problem details. We send both the same mistakes.

use honig::http::Method;
use shop::Shop;
use shop::api::{internal, public};
use shop::demo::{request, shown};
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let shop = Arc::new(Shop::default());
    let internal = internal::Server::new(Arc::clone(&shop)).into_service();
    let public = public::Server::new(shop).into_service();
    let staff = format!("Bearer {}", shop::TOKEN);
    let auth = [("authorization", staff.as_str())];

    // A handler refuses a cursor that it never sent with the `default` response: `400` and `types::Error`.
    let cursor = request(Method::GET, "/products?cursor=abc", &auth, "")?;
    let answer = internal.handle(cursor).await;
    println!("internal, unknown cursor:   {}", shown(answer).await?);
    // The server refuses a method that the path does not have, in the format of `error_response`. Another path has
    // `DELETE`: a method that no path has gets `501`.
    let delete = request(Method::DELETE, "/products", &auth, "")?;
    let answer = internal.handle(delete).await;
    println!("internal, DELETE /products: {}", shown(answer).await?);

    // The public API keeps the default problem body: each invalid value has a pointer into the request.
    let answer = public.handle(request(Method::GET, "/products/abc", &[], "")?).await;
    println!("public, product ID abc:     {}", shown(answer).await?);
    let answer = public.handle(request(Method::DELETE, "/products", &[], "")?).await;
    println!("public, DELETE /products:   {}", shown(answer).await?);
    // A response that the operation declares is no error of the server: the handler returns its variant.
    let answer = public.handle(request(Method::GET, "/products/99", &[], "")?).await;
    println!("public, no product 99:      {}", shown(answer).await?);
    Ok(())
}
