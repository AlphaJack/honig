//! Sign in with OAuth2: the web shop acts for a shopper with the authorization code flow and PKCE, and never sees
//! the shopper's password. The shop runs in memory: its public API is the authorization server too.

use honig::OAuthClient;
use honig::Pkce;
use shop::api::public::{self as api, operations as ops};
use shop::{AccountId, Shop};
use std::sync::Arc;

const REDIRECT_URI: &str = "https://shop.example.com/signed-in";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let shop = Arc::new(Shop::default());
    let client = api::Client::new("", api::Server::new(Arc::clone(&shop)).into_service())?;
    // The web shop at the authorization server: a public client, so with no secret.
    let app = OAuthClient::new("web-shop");

    // Step 1: send the shopper to the authorization page. Keep the PKCE pair and the state until step 2.
    let pkce = Pkce::new()?;
    let state = format!("{:016x}", getrandom::u64()?);
    let scopes = [ops::AccountScope::OrdersRead];
    let url = api::oauth::account::authorization_url(&app, REDIRECT_URI, &scopes, &state, &pkce);
    let url = reqwest::Url::parse(&url)?;
    println!("authorization page: {}{}", url.origin().ascii_serialization(), url.path());

    // In a browser, the shopper signs in on that page and agrees. Here the consent page of the shop does it for ann.
    let query = |name: &str| url.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned());
    let mut request = ops::authorize::Params::builder()
        .response_type(query("response_type").unwrap_or_default())
        .client_id(query("client_id").unwrap_or_default())
        .redirect_uri(query("redirect_uri").unwrap_or_default())
        .build();
    request.scope = query("scope");
    request.state = query("state");
    request.code_challenge = query("code_challenge");
    request.code_challenge_method = query("code_challenge_method");
    let code = shop.consent(&request, AccountId(0)).map_err(|_refused| "the consent page refused the request")?;

    // Step 2: the shopper comes back to the redirect URI with the code and the state. Check the state, then exchange
    // the code and the PKCE verifier for a token.
    if request.state != Some(state) {
        return Err("the state differs: this sign-in did not start here".into());
    }
    println!("redirected back:    with a code and the state of this sign-in");
    let token = api::oauth::account::exchange_code(&client, &app, &code, REDIRECT_URI, &pkce).await?;
    let refresh = if token.refresh_token.is_some() { "with" } else { "without" };
    println!("token:              valid for {} s, {refresh} a refresh token", token.expires_in.unwrap_or_default());

    // The client renews the token with its refresh token before it expires. Clones of it share the token.
    let shopper = client.clone().with_account(api::oauth::account::refreshing(&client, app.clone(), token));
    let orders = shopper.list_orders().await?.into_result()?;
    println!("ann's orders:       {} so far", orders.len());

    // A code is accepted once.
    let again = api::oauth::account::exchange_code(&client, &app, &code, REDIRECT_URI, &pkce).await;
    println!("same code again:    {}", if again.is_err() { "refused" } else { "accepted" });
    Ok(())
}
