//! The authorization code flow with PKCE: the client against a token endpoint of the test, then against the token
//! endpoint of the shop. Both check the code, the redirect URI and the PKCE verifier.

use honig::__private::body_response;
use honig::Pkce;
use honig::Refreshing;
use honig::http::HeaderValue;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use super::{AccountScope, Shop, api, ops, shop, types};

// ANCHOR: url
const CLIENT_ID: &str = "web-shop";
const REDIRECT_URI: &str = "https://shop.example.com/signed-in";

/// Step 1: the page to send the shopper to.
fn authorization_url(pkce: &honig::Pkce, state: &str) -> String {
    let scopes = [AccountScope::OrdersRead];
    api::oauth::account::authorization_url(CLIENT_ID, REDIRECT_URI, &scopes, state, pkce)
}
// ANCHOR_END: url

// ANCHOR: code
/// Step 2: the shopper came back with `code`. Returns a client that sends their token.
async fn sign_in(client: &api::Client, code: &str, pkce: &honig::Pkce) -> Result<api::Client, api::ClientError> {
    let token = api::oauth::account::exchange_code(client, CLIENT_ID, None, code, REDIRECT_URI, pkce).await?;
    Ok(client.clone().with_account(token.access_token))
}
// ANCHOR_END: code

// ANCHOR: refresh
/// Returns a client that sends `token` and renews it with its refresh token once it expires.
fn signed_in(client: &api::Client, token: honig::Token) -> api::Client {
    let anonymous = client.clone();
    let renew = move |expired: honig::Token| {
        let client = anonymous.clone();
        async move {
            let Some(refresh) = expired.refresh_token else {
                return Err(api::ClientError::MissingCredentials("a refresh token: sign in again".to_owned()));
            };
            api::oauth::account::refresh(&client, CLIENT_ID, None, &refresh).await
        }
    };
    client.clone().with_account(Refreshing::new(token, renew))
}
// ANCHOR_END: refresh

fn field(pairs: &str, name: &str) -> Option<String> {
    let pairs: Vec<(String, String)> = serde_urlencoded::from_str(pairs).ok()?;
    pairs.into_iter().find(|(key, _)| key == name).map(|(_, value)| value)
}

/// Answers the token `read` to the code `c-1` with the verifier of `challenge`, and `write` to the refresh token `r-1`.
fn token_endpoint(challenge: &str, form: &str) -> api::Response {
    let json =
        |status, body: serde_json::Value| body_response(status, "application/json", body.to_string().into_bytes());
    let is = |name: &str, want: &str| field(form, name).as_deref() == Some(want);
    let proven = field(form, "code_verifier").is_some_and(|v| Pkce::from_verifier(&v).challenge == challenge);
    let code = is("grant_type", "authorization_code")
        && is("code", "c-1")
        && is("client_id", CLIENT_ID)
        && is("redirect_uri", REDIRECT_URI)
        && proven;
    let refresh = is("grant_type", "refresh_token") && is("refresh_token", "r-1");
    if code {
        json(
            200,
            serde_json::json!({"access_token": "read", "token_type": "Bearer", "expires_in": 0,
            "refresh_token": "r-1"}),
        )
    } else if refresh {
        json(200, serde_json::json!({"access_token": "write", "token_type": "Bearer", "expires_in": 3600}))
    } else {
        json(400, serde_json::json!({"error": "invalid_grant"}))
    }
}

/// A client of the shop and what its requests carried.
struct Recorded {
    client: api::Client,
    /// The `Authorization` of each request to the shop.
    bearer: Arc<Mutex<Vec<Option<HeaderValue>>>>,
    /// How many refresh grants arrived.
    refreshes: Arc<AtomicU32>,
}

/// Serves the shop and a token endpoint with fixed tokens. A token request waits a turn of the executor, as a call over the
/// network does.
fn served(challenge: String) -> Recorded {
    let service = api::Server::new(shop()).into_service();
    let (bearer, refreshes) = (Arc::new(Mutex::new(vec![])), Arc::new(AtomicU32::new(0)));
    let (seen, refreshed) = (Arc::clone(&bearer), Arc::clone(&refreshes));
    let transport = tower::service_fn(move |req: api::Request| {
        let answered = if req.uri().path() == "/api/v1/oauth/token" {
            let form = String::from_utf8_lossy(req.body().bytes()).into_owned();
            if field(&form, "grant_type").as_deref() == Some("refresh_token") {
                refreshed.fetch_add(1, Ordering::Relaxed);
            }
            Err(token_endpoint(&challenge, &form))
        } else {
            seen.lock().unwrap().push(req.headers().get("authorization").cloned());
            Ok(service.handle(req))
        };
        async move {
            Ok::<_, std::convert::Infallible>(match answered {
                Ok(served) => served.await,
                Err(token) => {
                    tokio::task::yield_now().await;
                    token
                }
            })
        }
    });
    Recorded { client: api::Client::new(transport), bearer, refreshes }
}

#[tokio::test]
async fn a_shopper_signs_in_with_a_code_and_a_shared_client_sends_the_token() {
    let pkce = Pkce::new().unwrap();
    let url = authorization_url(&pkce, "state-1");
    let (page, query) = url.split_once('?').unwrap();
    assert_eq!(page, "https://shop.example.com/api/v1/oauth/authorize");
    assert_eq!(field(query, "scope").as_deref(), Some("orders:read"));
    assert_eq!(field(query, "state").as_deref(), Some("state-1"));
    assert_eq!(field(query, "code_challenge_method").as_deref(), Some("S256"));
    let Recorded { client: anonymous, bearer, .. } = served(field(query, "code_challenge").unwrap());

    let forged = Pkce::new().unwrap();
    assert!(sign_in(&anonymous, "c-1", &forged).await.is_err(), "another verifier proves nothing");
    let shopper = Arc::new(sign_in(&anonymous, "c-1", &pkce).await.unwrap());
    let orders: Vec<types::Order> = Arc::clone(&shopper).list_orders().await.unwrap().into_result().unwrap();
    assert!(orders.is_empty());
    assert_eq!(*bearer.lock().unwrap(), [Some(honig::http::HeaderValue::from_static("Bearer read"))]);
}

#[tokio::test]
async fn concurrent_requests_after_expiry_share_one_refresh() {
    let pkce = Pkce::new().unwrap();
    let Recorded { client: anonymous, bearer, refreshes } = served(pkce.challenge.clone());
    let token = api::oauth::account::exchange_code(&anonymous, CLIENT_ID, None, "c-1", REDIRECT_URI, &pkce).await;
    let shopper = signed_in(&anonymous, token.unwrap());
    let cancel = || shopper.cancel_order(ops::cancel_order::Params::new(0));
    let (first, second) = tokio::join!(cancel(), cancel());
    // Past the token check: the account has no order 0, where an old token would answer 401.
    assert_eq!(first.unwrap(), ops::cancel_order::Response::NotFound, "the new token may write");
    assert_eq!(second.unwrap(), ops::cancel_order::Response::NotFound);
    assert_eq!(refreshes.load(Ordering::Relaxed), 1);
    let write = Some(HeaderValue::from_static("Bearer write"));
    assert_eq!(*bearer.lock().unwrap(), [write.clone(), write]);
}

/// The request of the authorization page, as the consent page of the shop gets it.
fn consent_request(url: &str) -> ops::authorize::Params {
    let (_, query) = url.split_once('?').unwrap();
    ops::authorize::Params {
        response_type: field(query, "response_type").unwrap(),
        client_id: field(query, "client_id").unwrap(),
        redirect_uri: field(query, "redirect_uri").unwrap(),
        scope: field(query, "scope"),
        state: field(query, "state"),
        code_challenge: field(query, "code_challenge"),
        code_challenge_method: field(query, "code_challenge_method"),
    }
}

#[tokio::test]
async fn the_token_endpoint_of_the_shop_accepts_a_code_and_a_refresh_token_once() {
    let pkce = Pkce::new().unwrap();
    let shop = Arc::new(Shop::default());
    let code = shop.consent(&consent_request(&authorization_url(&pkce, "state-1")), "ann").unwrap();
    let service = api::Server::new(Arc::clone(&shop)).into_service();
    let transport = tower::service_fn(move |req: api::Request| {
        let answered = service.handle(req);
        async move { Ok::<_, std::convert::Infallible>(answered.await) }
    });
    let anonymous = api::Client::new(transport);

    let forged = Pkce::new().unwrap();
    assert!(sign_in(&anonymous, &code, &forged).await.is_err(), "another verifier proves nothing");
    let shopper = sign_in(&anonymous, &code, &pkce).await.unwrap();
    assert!(shopper.list_orders().await.unwrap().into_result().unwrap().is_empty());
    assert!(sign_in(&anonymous, &code, &pkce).await.is_err(), "a code is accepted once");

    let code = shop.consent(&consent_request(&authorization_url(&pkce, "state-2")), "ann").unwrap();
    let token = api::oauth::account::exchange_code(&anonymous, CLIENT_ID, None, &code, REDIRECT_URI, &pkce).await;
    let refresh_token = token.unwrap().refresh_token.unwrap();
    assert!(api::oauth::account::refresh(&anonymous, CLIENT_ID, None, &refresh_token).await.is_ok());
    let again = api::oauth::account::refresh(&anonymous, CLIENT_ID, None, &refresh_token).await;
    assert!(again.is_err(), "a refresh token is accepted once");
}
