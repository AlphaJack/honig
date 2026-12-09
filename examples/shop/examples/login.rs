//! A session cookie: a shopper creates an account, signs in, checks out with the cookie and its CSRF token, and signs
//! out. A browser would keep the cookie. Here the program does, and the shop runs in memory.

use shop::Shop;
use shop::api::public::{self as api, operations as ops, types};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = api::Client::new("", api::Server::new(Shop::default()).into_service())?;
    let account = types::AccountRequest::builder().email("ann@example.com").password("correct horse").build()?;
    let created = client.create_account(ops::create_account::Params::new(account)).await?.into_result()?;
    println!("account created:         {} with the id {}", created.email.as_str(), created.id);

    // The answer to a sign-in sets the session cookie and gives the CSRF token of that session.
    let credentials = types::Credentials::builder().email("ann@example.com").password("correct horse").build()?;
    let signed_in = client.sign_in(ops::sign_in::Params::new(credentials)).await?.into_result()?;
    let cookie = signed_in.set_cookie.cookies().and_then(|cookies| cookies.first()).ok_or("no cookie")?;
    let (name, session) = cookie.split(';').next().and_then(|pair| pair.split_once('=')).ok_or("no session")?;
    println!("signed in, cookie:       {name}, {}", cookie.split("; ").skip(1).collect::<Vec<_>>().join(", "));

    // The checkout needs the cookie and the CSRF token together.
    let shopper = client.with_session(session.to_owned()).with_csrf(signed_in.x_csrf_token);
    let item = types::CartItem::builder().sku("ACA-0500").quantity(2).build()?;
    let cart = types::Cart::builder().items(vec![item]).build()?;
    let order = shopper.checkout(ops::checkout::Params::new(cart.clone())).await?.into_result()?;
    println!("checkout:                {} jars for {} euros", order.jars, order.total.as_str());

    // Signing out clears the cookie: the session ends on the server, and `Max-Age=0` tells the browser.
    let signed_out = shopper.sign_out().await?.into_result()?;
    let cleared = signed_out.cookies().and_then(|cookies| cookies.first()).ok_or("no cookie")?;
    println!("signed out, cookie:      {}", if cleared.contains("Max-Age=0") { "cleared" } else { "kept" });
    // The cookie of an ended session is refused.
    let again = shopper.checkout(ops::checkout::Params::new(cart)).await;
    println!("checkout after sign-out: {}", if again.is_err() { "refused" } else { "accepted" });
    Ok(())
}
