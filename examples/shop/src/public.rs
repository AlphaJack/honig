//! The public API: the products, the accounts and the orders, for the web shop and the apps of others.

use argon2::Argon2;
use argon2::password_hash::{PasswordHasher as _, PasswordVerifier as _, phc::PasswordHash};
use base64::Engine as _;
use honig::http::StatusCode;
use rust_decimal::Decimal;
use std::collections::BTreeMap;

use crate::api::internal::operations::StaffScope;
use crate::api::public::{self as api, operations as ops, operations::AccountScope, types};
use crate::{Granted, Shop, digest, lock, unavailable};

// ANCHOR: accounts
/// A shopper who signed in on the web shop.
#[derive(Clone)]
pub struct Shopper {
    pub(crate) session: [u8; 32],
    /// The account that signed in.
    pub(crate) account: String,
    /// The CSRF token that the web shop got at sign-in. Only a page of the shop knows it.
    pub(crate) csrf: [u8; 32],
    /// When the session ends on the server, as the cookie ends in the browser.
    pub(crate) expires: honig::jiff::Timestamp,
}

/// The orders by ID, each with the account that placed it. IDs count up from 0 and are never reused.
#[derive(Default)]
pub(crate) struct Orders {
    next_id: i64,
    by_id: BTreeMap<i64, (String, types::Order)>,
}

/// A jar on offer: its price and the percentage off for a visitor and for an account.
pub(crate) struct Offer {
    pub(crate) name: String,
    pub(crate) price: honig::DecimalStr,
    pub(crate) anonymous: types::DealPercentOff,
    pub(crate) signed_in: types::DealPercentOff,
}

/// A promo code: the percentage that it takes off and when it ends.
pub(crate) struct Promo {
    pub(crate) percent_off: u8,
    pub(crate) ends: honig::jiff::Timestamp,
}
// ANCHOR_END: accounts

// ANCHOR: stored-account
pub(crate) struct StoredAccount {
    pub(crate) email: honig::EmailStr,
    pub(crate) password_hash: String,
}
// ANCHOR_END: stored-account

/// What the token endpoint accepts in exchange for a token.
pub(crate) enum Grant {
    /// A code from the consent page, for the redirect URI and the PKCE challenge of its request.
    Code {
        client_id: String,
        redirect_uri: String,
        challenge: String,
        granted: Granted<AccountScope>,
    },
    Refresh(Granted<AccountScope>),
    /// A device code of a staff tool. `member` is set once a member of the staff typed its user code.
    Device {
        user_code: String,
        scopes: Vec<StaffScope>,
        member: Option<String>,
    },
}

// ANCHOR: session-token
/// A random token of 32 bytes.
fn random_token() -> Result<String, api::ApiError> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(unavailable)?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

/// How long a session lasts, in seconds: one day.
pub(crate) const SESSION_SECONDS: u32 = 86_400;

fn session_cookie(token: &str, max_age: u32) -> api::SetCookie {
    api::SetCookie::new(format!("session={token}; Max-Age={max_age}; Path=/; HttpOnly; Secure; SameSite=Lax"))
}
// ANCHOR_END: session-token

// ANCHOR: password-hash
/// The Argon2 hash of `password`, computed off the async threads: hashing takes tens of milliseconds.
async fn hash_password(password: String) -> Result<String, api::ApiError> {
    let hashing = tokio::task::spawn_blocking(move || {
        Argon2::default().hash_password(password.as_bytes()).map(|hash| hash.to_string())
    });
    hashing.await.map_err(unavailable)?.map_err(unavailable)
}

/// Does `password` match the stored hash `stored`? A stored hash that does not parse is a fault of the shop, not a
/// wrong password.
async fn verify_password(stored: String, password: String) -> Result<bool, api::ApiError> {
    let verifying = tokio::task::spawn_blocking(move || {
        let hash = PasswordHash::new(&stored).map_err(unavailable)?;
        Ok(Argon2::default().verify_password(password.as_bytes(), &hash).is_ok())
    });
    verifying.await.map_err(unavailable)?
}

/// The hash that a sign-in with an unknown email checks, so that it takes as long as one with a known email.
const NO_ACCOUNT: &str =
    "$argon2id$v=19$m=19456,t=2,p=1$oiJd/vpHouh1MfKnvYggYQ$n7pMq+WsKT/OKe8Dc/afBWh5tifaztPk+5fGEAR5vJw";
// ANCHOR_END: password-hash

// ANCHOR: prices
/// The price of one jar in euros.
fn price(sku: &str) -> Option<Decimal> {
    match sku.split('-').next()? {
        "ACA" => Some(Decimal::new(890, 2)),
        "CHE" => Some(Decimal::new(750, 2)),
        _ => None,
    }
}

/// The total of `cart` in euros with `percent_off` taken off, rounded to the cent.
fn total(cart: &types::Cart, percent_off: u8) -> Result<honig::DecimalStr, api::ApiError> {
    let mut total = Decimal::ZERO;
    for item in cart.items.as_ref() {
        let price = price(item.sku.as_str()).ok_or_else(|| {
            api::ApiError::from(honig::Problem::new(StatusCode::UNPROCESSABLE_ENTITY, "the shop sells no such jar"))
        })?;
        total += price * Decimal::from(item.quantity.get());
    }
    let total = (total * Decimal::from(100 - percent_off) / Decimal::ONE_HUNDRED).round_dp(2);
    Ok(honig::DecimalStr::try_from(total.to_string())?)
}
// ANCHOR_END: prices

/// The page of `/oauth/authorize`. The shopper signs in on it and gives the app the scopes that it asks for.
const CONSENT_PAGE: &str = "<!doctype html><title>Honey shop</title><p>Sign in to give the app access to your orders.";

impl Shop {
    /// The code that the consent page gives the app of `request` once `account` signed in and agreed. The token
    /// endpoint accepts it once, from the same app with the same redirect URI and the verifier of the challenge.
    pub fn consent(&self, request: &ops::authorize::Params, account: &str) -> Result<String, api::ApiError> {
        let refused = |message| api::ApiError::from(honig::Problem::new(StatusCode::BAD_REQUEST, message));
        let challenge = request.code_challenge.clone().ok_or_else(|| refused("PKCE is required"))?;
        if request.code_challenge_method.as_deref() != Some("S256") {
            return Err(refused("the challenge method is S256"));
        }
        let scopes = request.scope.as_deref().unwrap_or_default().split(' ').map(AccountScope::from_name);
        let scopes = scopes.collect::<Option<Vec<_>>>().ok_or_else(|| refused("unknown scope"))?;
        let code = random_token()?;
        let grant = Grant::Code {
            client_id: request.client_id.clone(),
            redirect_uri: request.redirect_uri.clone(),
            challenge,
            granted: Granted { value: account.to_owned(), scopes },
        };
        lock(&self.grants)?.insert(digest(&code), grant);
        Ok(code)
    }

    /// The member of the staff `member` typed `user_code` on the page of the device flow and agreed. `false` when no
    /// device waits for this code.
    pub fn approve_device(&self, user_code: &str, member: &str) -> Result<bool, api::ApiError> {
        let mut grants = lock(&self.grants)?;
        let device = grants.values_mut().find_map(|grant| match grant {
            Grant::Device { user_code: code, member, .. } if code == user_code => Some(member),
            _ => None,
        });
        Ok(device.map(|approved| *approved = Some(member.to_owned())).is_some())
    }

    /// Sets the status of the order `order_id` and tells the feed of its account. `false` when there is no such order.
    pub fn set_status(&self, order_id: i64, status: types::OrderStatus) -> Result<bool, api::ApiError> {
        let mut orders = lock(&self.orders)?;
        let Some((owner, order)) = orders.by_id.get_mut(&order_id) else { return Ok(false) };
        order.status = status;
        let change = types::OrderStatusChange::new(order_id, status, honig::jiff::Timestamp::now());
        // No feed is open when nobody listens: the change is still stored.
        let _ = self.events.send((owner.clone(), change));
        Ok(true)
    }

    /// A token and a refresh token for `granted`.
    fn issue(&self, granted: Granted<AccountScope>) -> Result<ops::token::Response, api::ApiError> {
        let access_token = random_token()?;
        let refresh_token = random_token()?;
        lock(&self.tokens)?.insert(digest(&access_token), granted.clone());
        lock(&self.grants)?.insert(digest(&refresh_token), Grant::Refresh(granted));
        Ok(ops::token::Response::Ok(bearer(access_token, Some(refresh_token))))
    }
}

/// A bearer token that expires in an hour.
fn bearer(access_token: String, refresh_token: Option<String>) -> types::Token {
    types::Token { access_token, token_type: "Bearer".to_owned(), expires_in: Some(3600), refresh_token }
}

fn token_error(error: &str) -> Result<ops::token::Response, api::ApiError> {
    Ok(ops::token::Response::BadRequest(types::TokenError::new(error)))
}

impl api::Api for Shop {
    type Session = Shopper;
    type Csrf = [u8; 32];
    type Account = String;

    // ANCHOR: problem-instance
    /// The default problem with the trace ID of the request as its `instance`. A log line or a trace of the request
    /// then leads to the answer, whoever refused it: honig, a layer or a handler.
    fn error_response(rejection: api::Rejection) -> api::Response {
        use opentelemetry::trace::TraceContextExt as _;
        use tracing_opentelemetry::OpenTelemetrySpanExt as _;
        let mut problem = rejection.problem();
        let context = tracing::Span::current().context();
        let trace = context.span().span_context().trace_id();
        problem.instance = (trace != opentelemetry::trace::TraceId::INVALID).then(|| format!("urn:trace:{trace}"));
        problem.into_response()
    }
    // ANCHOR_END: problem-instance

    // ANCHOR: verify-session
    /// The shopper of a session cookie. The cookie carries the token that `sign_in` made; the shop stores only its
    /// SHA-256, so it hashes the cookie and looks up the `Shopper` stored under it. `None` for a token that no session
    /// has, one that `sign_out` ended or one past its expiry, which is removed: the server then answers 401.
    async fn verify_session(&self, cookie: &str, _: &api::Request) -> Result<Option<Shopper>, api::ApiError> {
        let mut sessions = lock(&self.sessions)?;
        let key = digest(cookie);
        if sessions.get(&key).is_some_and(|shopper| shopper.expires <= honig::jiff::Timestamp::now()) {
            sessions.remove(&key);
        }
        Ok(sessions.get(&key).cloned())
    }
    // ANCHOR_END: verify-session

    /// Any header passes: only the session says which CSRF token is right.
    async fn verify_csrf(&self, header: &str, _: &api::Request) -> Result<Option<[u8; 32]>, api::ApiError> {
        Ok(Some(digest(header)))
    }

    // ANCHOR: scopes
    async fn verify_account(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<String, AccountScope>>, api::ApiError> {
        Ok(lock(&self.tokens)?.get(&digest(token)).cloned())
    }
    // ANCHOR_END: scopes

    async fn list_products(&self, _: &api::Context<'_>) -> Result<ops::list_products::Response, api::ApiError> {
        let products = self.catalog.products().by_id.values().map(public_product).collect::<Result<_, _>>()?;
        Ok(ops::list_products::Response::Ok(products))
    }

    async fn get_product(
        &self,
        params: ops::get_product::Params,
        _: &api::Context<'_>,
    ) -> Result<ops::get_product::Response, api::ApiError> {
        Ok(match self.catalog.product(params.product_id) {
            Some(product) => ops::get_product::Response::Ok(public_product(&product)?),
            None => ops::get_product::Response::NotFound(types::Error::new("no such product")),
        })
    }

    async fn authorize(
        &self,
        params: ops::authorize::Params,
        _: &api::Context<'_>,
    ) -> Result<ops::authorize::Response, api::ApiError> {
        if params.response_type != "code" {
            return Err(api::ApiError::from(honig::Problem::new(StatusCode::BAD_REQUEST, "the response type is code")));
        }
        Ok(ops::authorize::Response::Ok(CONSENT_PAGE.to_owned()))
    }

    // ANCHOR: token-endpoint
    async fn token(
        &self,
        params: ops::token::Params,
        _: &api::Context<'_>,
    ) -> Result<ops::token::Response, api::ApiError> {
        let form = params.body;
        let presented = |value: &Option<String>| digest(value.as_deref().unwrap_or_default());
        match form.grant_type.as_str() {
            "authorization_code" => {
                let mut grants = lock(&self.grants)?;
                let Some(Grant::Code { client_id, redirect_uri, challenge, .. }) = grants.get(&presented(&form.code))
                else {
                    return token_error("invalid_grant");
                };
                let verifier = form.code_verifier.as_deref().map(honig::Pkce::from_verifier);
                let proven = verifier.is_some_and(|pkce| pkce.challenge == *challenge);
                if !proven
                    || form.client_id.as_ref() != Some(client_id)
                    || form.redirect_uri.as_ref() != Some(redirect_uri)
                {
                    return token_error("invalid_grant");
                }
                let Some(Grant::Code { granted, .. }) = grants.remove(&presented(&form.code)) else {
                    return token_error("invalid_grant");
                };
                drop(grants);
                self.issue(granted)
            }
            "refresh_token" => {
                let grant = lock(&self.grants)?.remove(&presented(&form.refresh_token));
                match grant {
                    Some(Grant::Refresh(granted)) => self.issue(granted),
                    _ => token_error("invalid_grant"),
                }
            }
            "urn:ietf:params:oauth:grant-type:device_code" => {
                let mut grants = lock(&self.grants)?;
                let key = presented(&form.device_code);
                match grants.get(&key) {
                    Some(Grant::Device { member: Some(_), .. }) => {}
                    Some(Grant::Device { member: None, .. }) => return token_error("authorization_pending"),
                    _ => return token_error("invalid_grant"),
                }
                let Some(Grant::Device { scopes, member: Some(member), .. }) = grants.remove(&key) else {
                    return token_error("invalid_grant");
                };
                let access_token = random_token()?;
                lock(&self.staff)?.insert(digest(&access_token), Granted { value: member, scopes });
                Ok(ops::token::Response::Ok(bearer(access_token, None)))
            }
            _ => token_error("unsupported_grant_type"),
        }
    }
    // ANCHOR_END: token-endpoint

    async fn authorize_device(
        &self,
        params: ops::authorize_device::Params,
        _: &api::Context<'_>,
    ) -> Result<ops::authorize_device::Response, api::ApiError> {
        let scopes = params.body.scope.as_deref().unwrap_or_default().split(' ').map(StaffScope::from_name);
        let scopes = scopes
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| api::ApiError::from(honig::Problem::new(StatusCode::BAD_REQUEST, "unknown scope")))?;
        let device_code = random_token()?;
        let user_code = random_token()?.chars().filter(char::is_ascii_alphanumeric).take(8).collect::<String>();
        let user_code = user_code.to_ascii_uppercase();
        let grant = Grant::Device { user_code: user_code.clone(), scopes, member: None };
        lock(&self.grants)?.insert(digest(&device_code), grant);
        Ok(ops::authorize_device::Response::Ok(types::DeviceCode {
            device_code,
            user_code,
            verification_uri: "https://shop.example.com/device".to_owned(),
            expires_in: 600,
            interval: Some(self.poll_interval),
        }))
    }

    // ANCHOR: sign-up
    async fn create_account(
        &self,
        params: ops::create_account::Params,
        _: &api::Context<'_>,
    ) -> Result<ops::create_account::Response, api::ApiError> {
        let types::AccountRequest { email, password } = params.body;
        let taken = |accounts: &[StoredAccount]| accounts.iter().any(|account| account.email == email);
        if taken(&lock(&self.accounts)?) {
            return Ok(ops::create_account::Response::Conflict);
        }
        let password_hash = hash_password(password.as_str().to_owned()).await?;
        // Another sign-up with this email may have finished while the password was hashed.
        let mut accounts = lock(&self.accounts)?;
        if taken(&accounts) {
            return Ok(ops::create_account::Response::Conflict);
        }
        let id = i64::try_from(accounts.len()).map_err(unavailable)?;
        accounts.push(StoredAccount { email: email.clone(), password_hash });
        Ok(ops::create_account::Response::Created(types::Account { id, email }))
    }
    // ANCHOR_END: sign-up

    // ANCHOR: sign-in
    async fn sign_in(
        &self,
        params: ops::sign_in::Params,
        ctx: &api::Context<'_>,
    ) -> Result<ops::sign_in::Response, api::ApiError> {
        let types::Credentials { email, password } = params.body;
        let stored = lock(&self.accounts)?.iter().find(|a| a.email == email).map(|a| a.password_hash.clone());
        // An unknown email checks a hash too, so the time of the answer does not tell which emails have an account.
        let known = stored.is_some();
        let matches =
            verify_password(stored.unwrap_or_else(|| NO_ACCOUNT.to_owned()), password.as_str().to_owned()).await?;
        if !(known && matches) {
            return Ok(ops::sign_in::Response::Unauthorized);
        }
        let token = random_token()?;
        let csrf = random_token()?;
        let expires = honig::jiff::Timestamp::now() + honig::jiff::SignedDuration::from_secs(SESSION_SECONDS.into());
        let shopper =
            Shopper { session: digest(&token), account: email.as_str().to_owned(), csrf: digest(&csrf), expires };
        let mut sessions = lock(&self.sessions)?;
        // Signing in again ends the session of the cookie that the browser still sends.
        for old in previous_sessions(ctx.headers()) {
            sessions.remove(&digest(old));
        }
        sessions.insert(shopper.session, shopper);
        Ok(ops::sign_in::Response::NoContent {
            set_cookie: session_cookie(&token, SESSION_SECONDS),
            x_csrf_token: csrf,
        })
    }
    // ANCHOR_END: sign-in

    // ANCHOR: sign-out
    async fn sign_out(
        &self,
        security: ops::sign_out::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::sign_out::Response, api::ApiError> {
        let ops::sign_out::Security::SessionAndCsrf(shopper, csrf) = &security;
        let shopper = same_page(shopper, csrf)?;
        lock(&self.sessions)?.remove(&shopper.session);
        Ok(ops::sign_out::Response::NoContent { set_cookie: session_cookie("", 0) })
    }
    // ANCHOR_END: sign-out

    // ANCHOR: deals
    async fn list_deals(
        &self,
        security: ops::list_deals::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::list_deals::Response, api::ApiError> {
        let mut deals = vec![];
        for offer in &self.deals {
            let percent_off = match &security {
                ops::list_deals::Security::Anonymous => offer.anonymous,
                ops::list_deals::Security::Session(_) => offer.signed_in,
            };
            let deal =
                types::Deal::builder().name(offer.name.as_str()).price(offer.price.clone()).percent_off(percent_off);
            deals.push(deal.build()?);
        }
        Ok(ops::list_deals::Response::Ok(deals))
    }
    // ANCHOR_END: deals

    // ANCHOR: checkout
    async fn checkout(
        &self,
        params: ops::checkout::Params,
        security: ops::checkout::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::checkout::Response, api::ApiError> {
        let ops::checkout::Security::SessionAndCsrf(shopper, csrf) = &security;
        same_page(shopper, csrf)?;
        let items = params.body.items.as_ref().iter();
        let Some(jars) = items.map(|item| item.quantity.get()).try_fold(0_i32, i32::checked_add) else {
            let refused = types::Error::new("the cart has too many jars");
            return Ok(ops::checkout::Response::UnprocessableEntity(refused));
        };
        let percent_off = match &params.body.promo_code {
            None => 0,
            Some(code) => match lock(&self.promos)?.get(code) {
                Some(promo) if promo.ends > honig::jiff::Timestamp::now() => promo.percent_off,
                _ => {
                    let refused = types::Error::new("the promo code is unknown or has expired");
                    return Ok(ops::checkout::Response::UnprocessableEntity(refused));
                }
            },
        };
        let total = total(&params.body, percent_off)?;
        let mut orders = lock(&self.orders)?;
        let id = orders.next_id;
        let order = types::Order::builder().id(id).status(types::OrderStatus::Paid).jars(jars).total(total).build()?;
        orders.next_id += 1;
        orders.by_id.insert(id, (shopper.account.clone(), order.clone()));
        Ok(ops::checkout::Response::Created(order))
    }
    // ANCHOR_END: checkout

    // ANCHOR: list-orders
    async fn list_orders(
        &self,
        security: ops::list_orders::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::list_orders::Response, api::ApiError> {
        let account = match &security {
            ops::list_orders::Security::Session(shopper) => &shopper.account,
            ops::list_orders::Security::Account(account) => account,
        };
        let orders = lock(&self.orders)?;
        let own = orders.by_id.values().filter(|(owner, _)| owner == account).map(|(_, order)| order.clone());
        Ok(ops::list_orders::Response::Ok(own.collect()))
    }
    // ANCHOR_END: list-orders

    // ANCHOR: order-events
    async fn order_events(
        &self,
        security: ops::order_events::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::order_events::Response, api::ApiError> {
        let account = match security {
            ops::order_events::Security::Session(shopper) => shopper.account,
            ops::order_events::Security::Account(account) => account,
        };
        let changes = self.events.subscribe();
        let own = futures_util::stream::unfold(changes, move |mut changes| {
            let account = account.clone();
            async move {
                loop {
                    match changes.recv().await {
                        Ok((owner, change)) if owner == account => {
                            let item = types::OrderEventsOkItem::new(types::OrderEventsOkItemData(change));
                            return Some((item, changes));
                        }
                        Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                    }
                }
            }
        });
        Ok(ops::order_events::Response::Ok(honig::Items::stream(own)))
    }
    // ANCHOR_END: order-events

    async fn cancel_order(
        &self,
        params: ops::cancel_order::Params,
        security: ops::cancel_order::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::cancel_order::Response, api::ApiError> {
        let account = match &security {
            ops::cancel_order::Security::SessionAndCsrf(shopper, csrf) => &same_page(shopper, csrf)?.account,
            ops::cancel_order::Security::Account(account) => account,
        };
        let mut orders = lock(&self.orders)?;
        if !orders.by_id.get(&params.order_id).is_some_and(|(owner, _)| owner == account) {
            return Ok(ops::cancel_order::Response::NotFound);
        }
        orders.by_id.remove(&params.order_id);
        Ok(ops::cancel_order::Response::NoContent)
    }

    async fn set_gift_note(
        &self,
        params: ops::set_gift_note::Params,
        security: ops::set_gift_note::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::set_gift_note::Response, api::ApiError> {
        let account = match &security {
            ops::set_gift_note::Security::SessionAndCsrf(shopper, csrf) => &same_page(shopper, csrf)?.account,
            ops::set_gift_note::Security::Account(account) => account,
        };
        if !lock(&self.orders)?.by_id.get(&params.order_id).is_some_and(|(owner, _)| owner == account) {
            return Ok(ops::set_gift_note::Response::NotFound);
        }
        Ok(ops::set_gift_note::Response::NoContent)
    }
}

/// The `session` cookies of a request.
fn previous_sessions(headers: &honig::http::HeaderMap) -> impl Iterator<Item = &str> {
    let cookies = headers.get_all(honig::http::header::COOKIE).into_iter().filter_map(|value| value.to_str().ok());
    cookies.flat_map(|line| line.split(';')).filter_map(|pair| pair.trim().strip_prefix("session="))
}

// ANCHOR: csrf
/// The CSRF header must be the token of the session: a page of another site sends the cookie, never the header.
fn same_page<'a>(shopper: &'a Shopper, csrf: &[u8; 32]) -> Result<&'a Shopper, api::ApiError> {
    if shopper.csrf == *csrf {
        Ok(shopper)
    } else {
        Err(api::ApiError::from(honig::Problem::new(
            StatusCode::FORBIDDEN,
            "the CSRF token is not the one of the session",
        )))
    }
}
// ANCHOR_END: csrf

/// A product of the catalog as the public API shows it: both APIs describe the same JSON.
fn public_product(product: &crate::api::internal::types::Product) -> Result<types::Product, api::ApiError> {
    let json = serde_json::to_value(product).map_err(unavailable)?;
    serde_json::from_value(json).map_err(unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;

    // ANCHOR: deal-price
    /// What one jar costs with the deal, rounded to the cent.
    fn deal_price(deal: &types::Deal) -> Result<Decimal, rust_decimal::Error> {
        let deal = deal.as_ref();
        let price: Decimal = deal.price.as_str().parse()?;
        let factor = Decimal::from(100 - deal.percent_off.get()) / Decimal::ONE_HUNDRED;
        Ok((price * factor).round_dp(2))
    }
    // ANCHOR_END: deal-price

    const CART: &str = r#"{"items": [{"sku": "ACA-0500", "quantity": 2}, {"sku": "CHE-0250", "quantity": 1}]}"#;

    #[test]
    fn a_total_and_a_deal_lose_no_cent() {
        let cart: types::Cart = serde_json::from_str(CART).unwrap();
        assert_eq!(total(&cart, 0).unwrap().as_str(), "25.30");
        assert_eq!(total(&cart, 10).unwrap().as_str(), "22.77");
        let deal = types::Deal::builder().name("Chestnut honey").price("7.50").percent_off(15).build().unwrap();
        assert_eq!(deal_price(&deal).unwrap().to_string(), "6.38");
        let refused = serde_json::from_str::<types::Deal>(r#"{"name": "x", "price": "7,50", "percentOff": 10}"#);
        assert!(refused.is_err(), "a price that is no decimal does not decode");
    }
}
