//! Who sent each request and what it may do. We send the public API of the shop requests with and without a session,
//! its CSRF token and the tokens of apps, and the internal API a report of the warehouse with its client certificate.

use honig::Body;
use honig::http::{Error, Method, Request};
use shop::Shop;
use shop::api::public::operations::AccountScope;
use shop::api::{internal, public};

const CART: &str = r#"{"items": [{"sku": "ACA-0500", "quantity": 2}]}"#;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Two sessions of the web shop with their CSRF tokens, and two tokens of an app: one may read the orders.
    let shop = Shop::default()
        .with_deal("Chestnut honey", "7.50".try_into()?, 10.try_into()?, 15.try_into()?)
        .with_session("s-ann", "c-ann", "ann")
        .with_session("s-bob", "c-bob", "bob")
        .with_grant("read", "ann", &[AccountScope::OrdersRead])
        .with_grant("none", "ann", &[]);
    let public = public::Server::new(shop).into_service();

    // The deals accept anyone, and a session gets a better one. A session that `verify_session` refuses is no
    // visitor: `401`.
    let deals = [
        ("deals, anonymous:", None),
        ("deals, ann's session:", Some("session=s-ann")),
        ("deals, forged session:", Some("session=forged")),
    ];
    for (label, cookie) in deals {
        let headers: Vec<_> = cookie.map(|cookie| ("cookie", cookie)).into_iter().collect();
        println!("{label:<29} {}", shown(public.handle(request(Method::GET, "/deals", &headers, "")?)).await);
    }

    // The checkout needs the session and the CSRF token of that session, together.
    let checkouts = [
        ("checkout, no CSRF token:", vec![("cookie", "session=s-ann")]),
        ("checkout, bob's CSRF token:", vec![("cookie", "session=s-ann"), ("x-csrf-token", "c-bob")]),
        ("checkout, ann's CSRF token:", vec![("cookie", "session=s-ann"), ("x-csrf-token", "c-ann")]),
    ];
    for (label, mut headers) in checkouts {
        headers.push(("content-type", "application/json"));
        println!("{label:<29} {}", shown(public.handle(request(Method::POST, "/checkout", &headers, CART)?)).await);
    }

    // The orders accept the session, or a token of an app with `orders:read`. A token without it gets `403`.
    let apps = [("orders, app with orders:read:", "Bearer read"), ("orders, app without it:", "Bearer none")];
    for (label, token) in apps {
        let orders = request(Method::GET, "/orders", &[("authorization", token)], "")?;
        println!("{label:<29} {}", shown(public.handle(orders)).await);
    }

    // The warehouse reports the stock with a client certificate. The TLS terminator verified it and says so in headers,
    // with the secret that only it and the shop know.
    let internal = internal::Server::new(Shop::default().with_proxy_secret("proxy-secret".to_owned())).into_service();
    for (label, verified) in [("stock, verified certificate:", "SUCCESS"), ("stock, failed certificate:", "FAILED")] {
        let headers = [
            ("x-proxy-secret", "proxy-secret"),
            ("x-client-verify", verified),
            ("x-client-subject", "CN=warehouse"),
            ("content-type", "application/json"),
        ];
        let stock = request(Method::POST, "/stock", &headers, r#"{"sku": "ACA-0500", "jars": 7}"#)?;
        println!("{label:<29} {}", shown(internal.handle(stock)).await);
    }
    Ok(())
}

/// A request with these headers and this body.
fn request(method: Method, path: &str, headers: &[(&str, &str)], body: &'static str) -> Result<Request<Body>, Error> {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.body(Body::new(body))
}

/// The status and the body of an answer, on one line.
async fn shown(answer: impl Future<Output = honig::Response>) -> String {
    let answer = answer.await;
    format!("{} {}", answer.status().as_u16(), String::from_utf8_lossy(answer.body().bytes())).trim_end().to_owned()
}
