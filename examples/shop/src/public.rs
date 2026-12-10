//! The public API: the products, the accounts and the orders, for the web shop and the apps of others.

use argon2::Argon2;
use argon2::password_hash::{PasswordHasher as _, PasswordVerifier as _, phc::PasswordHash};
use honig::http::StatusCode;
use rust_decimal::Decimal;
use std::collections::BTreeMap;

use crate::api::internal::operations::StaffScope;
use crate::api::public::{self as api, operations as ops, operations::AccountScope, types};
use crate::{Granted, Shop, digest, in_seconds, lock, unavailable, unexpired};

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

// The session and the CSRF token stay out of logs.
impl std::fmt::Debug for Shopper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shopper").field("account", &self.account).finish_non_exhaustive()
    }
}

pub(crate) struct StoredAccount {
    pub(crate) email: honig::EmailStr,
    pub(crate) password_hash: String,
}

/// What the token endpoint accepts in exchange for a token.
pub(crate) enum Grant {
    /// A code from the consent page, for the redirect URI and the PKCE challenge of its request, until `expires`.
    Code {
        client_id: String,
        redirect_uri: String,
        challenge: String,
        granted: Granted<AccountScope>,
        expires: honig::jiff::Timestamp,
    },
    /// A refresh token. It has no end: the token endpoint accepts it once and replaces it.
    Refresh(Granted<AccountScope>),
    /// A device code of a staff tool, until `expires`. `member` is set once a member of the staff typed its user code.
    Device { user_code: String, scopes: Vec<StaffScope>, member: Option<String>, expires: honig::jiff::Timestamp },
}

/// How long a token lasts, in seconds: one hour.
pub(crate) const TOKEN_SECONDS: u32 = 3600;
/// How long a device code lasts, in seconds: ten minutes.
const DEVICE_SECONDS: u32 = 600;
/// How long a code from the consent page lasts, in seconds: one minute.
const CODE_SECONDS: u32 = 60;

// ANCHOR: session-token
/// A random token of 32 bytes.
pub(crate) fn random_token() -> Result<String, api::ApiError> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(unavailable)?;
    Ok(encodify::base64::URL_SAFE_NO_PAD.encode(bytes))
}

/// How long a session lasts, in seconds: one day.
pub(crate) const SESSION_SECONDS: u32 = 86_400;

fn session_cookie(token: &str, max_age: u32) -> api::SetCookie {
    api::SetCookie::new(format!("session={token}; Max-Age={max_age}; Path=/; HttpOnly; Secure; SameSite=Lax"))
}
// ANCHOR_END: session-token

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

/// The price of one jar in euros.
fn price(sku: &str) -> Option<Decimal> {
    match sku.split('-').next()? {
        "ACA" => Some(Decimal::new(890, 2)),
        "CHE" => Some(Decimal::new(750, 2)),
        _ => None,
    }
}

/// The total of `cart` in euros with `percent_off` taken off, rounded to the cent. `None` when the shop sells no jar of
/// an item.
fn total(cart: &types::Cart, percent_off: u8) -> Result<Option<honig::DecimalStr>, api::ApiError> {
    let mut total = Decimal::ZERO;
    for item in cart.items.as_ref() {
        let Some(price) = price(item.sku.as_str()) else { return Ok(None) };
        total += price * Decimal::from(item.quantity.get());
    }
    let total = (total * Decimal::from(100 - percent_off) / Decimal::ONE_HUNDRED).round_dp(2);
    Ok(Some(honig::DecimalStr::try_from(total.to_string())?))
}

/// The page of `/oauth/authorize`. The shopper signs in on it and gives the app the scopes that it asks for.
const CONSENT_PAGE: &str = "<!doctype html><title>Honey shop</title><p>Sign in to give the app access to your orders.";

/// The problem details that the server sends for `status`, with the shop's own `detail`.
pub fn problem(status: StatusCode, detail: &str) -> types::Problem {
    let sent = honig::Problem::new(status, detail);
    types::Problem::builder().type_(sent.r#type).title(sent.title).status(sent.status).detail(detail).build()
}

impl Shop {
    /// The code that the consent page gives the app of `request` once `account` signed in and agreed. The token
    /// endpoint accepts it once, from the same app with the same redirect URI and the verifier of the challenge.
    pub fn consent(&self, request: &ops::authorize::Params, account: &str) -> Result<String, api::ApiError> {
        let refused = |detail| api::ApiError::new(StatusCode::BAD_REQUEST, &problem(StatusCode::BAD_REQUEST, detail));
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
            granted: Granted::new(account.to_owned(), scopes),
            expires: in_seconds(CODE_SECONDS),
        };
        lock(&self.grants)?.insert(digest(&code), grant);
        Ok(code)
    }

    /// The member of the staff `member` typed `user_code` on the page of the device flow and agreed. `false` when no
    /// device waits for this code, or its device code ended.
    pub fn approve_device(&self, user_code: &str, member: &str) -> Result<bool, api::ApiError> {
        let mut grants = lock(&self.grants)?;
        let now = honig::jiff::Timestamp::now();
        let device = grants.values_mut().find_map(|grant| match grant {
            Grant::Device { user_code: code, member, expires, .. } if code == user_code && *expires > now => {
                Some(member)
            }
            Grant::Device { .. } | Grant::Code { .. } | Grant::Refresh(_) => None,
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
        self.events.send((owner.clone(), change)).ok();
        Ok(true)
    }

    /// A token and a refresh token for `granted`.
    fn issue(&self, granted: Granted<AccountScope>) -> Result<ops::token::Response, api::ApiError> {
        let access_token = random_token()?;
        let refresh_token = random_token()?;
        lock(&self.tokens)?.insert(digest(&access_token), (granted.clone(), in_seconds(TOKEN_SECONDS)));
        lock(&self.grants)?.insert(digest(&refresh_token), Grant::Refresh(granted));
        Ok(ops::token::Response::Ok(bearer(access_token, Some(refresh_token))))
    }
}

/// A bearer token that expires in an hour.
fn bearer(access_token: String, refresh_token: Option<String>) -> types::Token {
    let mut token = types::Token::builder().access_token(access_token).token_type("Bearer").expires_in(TOKEN_SECONDS);
    if let Some(refresh_token) = refresh_token {
        token = token.refresh_token(refresh_token);
    }
    token.build()
}

fn token_error(error: &str) -> ops::token::Response {
    ops::token::Response::BadRequest(types::TokenError::new(error))
}

impl api::Api for Shop {
    type Session = Shopper;
    type Csrf = [u8; 32];
    type Account = String;

    // ANCHOR: problem-instance
    /// The body of a handler or a layer as it is. Else the default problem with the trace ID of the request as its
    /// `instance`: a log line or a trace of the request then leads to the answer.
    fn error_response(rejection: api::RejectedRequest) -> api::Response {
        if let Some(own) = rejection.own_response() {
            return own;
        }
        let mut problem = rejection.problem();
        problem.instance = honig::trace_id().map(|trace| format!("urn:trace:{trace}"));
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
    /// The account and the scopes of an app's token. The shop stores only the token's SHA-256, with the account, the
    /// scopes and when the token ends. `None` for a token that it never gave or one past its end, which is removed: the
    /// server then answers 401.
    async fn verify_account(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<String, AccountScope>>, api::ApiError> {
        let mut tokens = lock(&self.tokens)?;
        Ok(unexpired(&mut tokens, &digest(token)))
    }
    // ANCHOR_END: scopes

    async fn list_products(
        &self,
        _: ops::list_products::HandlerRequest,
    ) -> Result<ops::list_products::Response, api::ApiError> {
        let products = self.catalog.products().by_id.values().map(public_product).collect::<Result<_, _>>()?;
        Ok(ops::list_products::Response::Ok(products))
    }

    async fn get_product(
        &self,
        req: ops::get_product::HandlerRequest,
    ) -> Result<ops::get_product::Response, api::ApiError> {
        Ok(match self.catalog.product(req.params.product_id) {
            Some(product) => ops::get_product::Response::Ok(public_product(&product)?),
            None => ops::get_product::Response::NotFound(problem(StatusCode::NOT_FOUND, "no such product")),
        })
    }

    async fn authorize(&self, req: ops::authorize::HandlerRequest) -> Result<ops::authorize::Response, api::ApiError> {
        if req.params.response_type != "code" {
            let refused = problem(StatusCode::BAD_REQUEST, "the response type is code");
            return Ok(ops::authorize::Response::default(ops::authorize::DefaultStatus::BAD_REQUEST, refused));
        }
        Ok(ops::authorize::Response::Ok(CONSENT_PAGE.to_owned()))
    }

    // ANCHOR: token-endpoint
    async fn token(&self, req: ops::token::HandlerRequest) -> Result<ops::token::Response, api::ApiError> {
        let form = req.params.body;
        let presented = |value: &Option<String>| digest(value.as_deref().unwrap_or_default());
        match form.grant_type.as_str() {
            "authorization_code" => {
                let mut grants = lock(&self.grants)?;
                let Some(Grant::Code { client_id, redirect_uri, challenge, expires, .. }) =
                    grants.get(&presented(&form.code))
                else {
                    return Ok(token_error("invalid_grant"));
                };
                if *expires <= honig::jiff::Timestamp::now() {
                    grants.remove(&presented(&form.code));
                    return Ok(token_error("invalid_grant"));
                }
                let verifier = form.code_verifier.as_deref().map(honig::Pkce::from_verifier);
                let proven = verifier.is_some_and(|pkce| pkce.challenge == *challenge);
                if !proven
                    || form.client_id.as_ref() != Some(client_id)
                    || form.redirect_uri.as_ref() != Some(redirect_uri)
                {
                    return Ok(token_error("invalid_grant"));
                }
                let Some(Grant::Code { granted, .. }) = grants.remove(&presented(&form.code)) else {
                    return Ok(token_error("invalid_grant"));
                };
                drop(grants);
                self.issue(granted)
            }
            "refresh_token" => {
                let grant = lock(&self.grants)?.remove(&presented(&form.refresh_token));
                match grant {
                    Some(Grant::Refresh(granted)) => self.issue(granted),
                    _ => Ok(token_error("invalid_grant")),
                }
            }
            "urn:ietf:params:oauth:grant-type:device_code" => {
                let mut grants = lock(&self.grants)?;
                let key = presented(&form.device_code);
                match grants.get(&key) {
                    Some(Grant::Device { expires, .. }) if *expires <= honig::jiff::Timestamp::now() => {
                        grants.remove(&key);
                        return Ok(token_error("expired_token"));
                    }
                    Some(Grant::Device { member: Some(_), .. }) => {}
                    Some(Grant::Device { member: None, .. }) => return Ok(token_error("authorization_pending")),
                    _ => return Ok(token_error("invalid_grant")),
                }
                let Some(Grant::Device { scopes, member: Some(member), .. }) = grants.remove(&key) else {
                    return Ok(token_error("invalid_grant"));
                };
                let access_token = random_token()?;
                let granted = (Granted::new(member, scopes), in_seconds(TOKEN_SECONDS));
                lock(&self.staff)?.insert(digest(&access_token), granted);
                Ok(ops::token::Response::Ok(bearer(access_token, None)))
            }
            _ => Ok(token_error("unsupported_grant_type")),
        }
    }
    // ANCHOR_END: token-endpoint

    async fn authorize_device(
        &self,
        req: ops::authorize_device::HandlerRequest,
    ) -> Result<ops::authorize_device::Response, api::ApiError> {
        let scopes = req.params.body.scope.as_deref().unwrap_or_default().split(' ').map(StaffScope::from_name);
        let Some(scopes) = scopes.collect::<Option<Vec<_>>>() else {
            let refused = problem(StatusCode::BAD_REQUEST, "unknown scope");
            let status = ops::authorize_device::DefaultStatus::BAD_REQUEST;
            return Ok(ops::authorize_device::Response::default(status, refused));
        };
        let device_code = random_token()?;
        let user_code = random_token()?.chars().filter(char::is_ascii_alphanumeric).take(8).collect::<String>();
        let user_code = user_code.to_ascii_uppercase();
        let grant =
            Grant::Device { user_code: user_code.clone(), scopes, member: None, expires: in_seconds(DEVICE_SECONDS) };
        lock(&self.grants)?.insert(digest(&device_code), grant);
        let code = types::DeviceCode::builder()
            .device_code(device_code)
            .user_code(user_code)
            .verification_uri("https://shop.example.com/device")
            .expires_in(DEVICE_SECONDS)
            .interval(self.poll_interval)
            .build();
        Ok(ops::authorize_device::Response::Ok(code))
    }

    async fn create_account(
        &self,
        req: ops::create_account::HandlerRequest,
    ) -> Result<ops::create_account::Response, api::ApiError> {
        let types::AccountRequest { email, password } = req.params.body;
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
        Ok(ops::create_account::Response::Created(types::Account::builder().id(id).email(email).build()?))
    }

    // ANCHOR: sign-in
    async fn sign_in(&self, req: ops::sign_in::HandlerRequest) -> Result<ops::sign_in::Response, api::ApiError> {
        let types::Credentials { email, password } = req.params.body;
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
        let expires = in_seconds(SESSION_SECONDS);
        let shopper =
            Shopper { session: digest(&token), account: email.as_str().to_owned(), csrf: digest(&csrf), expires };
        let mut sessions = lock(&self.sessions)?;
        // Signing in again ends the session of the cookie that the browser still sends.
        for old in previous_sessions(req.context.headers()) {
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
        req: ops::sign_out::HandlerRequest<Self>,
    ) -> Result<ops::sign_out::Response, api::ApiError> {
        let ops::sign_out::Security::CsrfAndSession(csrf, shopper) = &req.security;
        let shopper = same_page(shopper, csrf)?;
        lock(&self.sessions)?.remove(&shopper.session);
        Ok(ops::sign_out::Response::NoContent { set_cookie: session_cookie("", 0) })
    }
    // ANCHOR_END: sign-out

    // ANCHOR: deals
    async fn list_deals(
        &self,
        req: ops::list_deals::HandlerRequest<Self>,
    ) -> Result<ops::list_deals::Response, api::ApiError> {
        let mut deals = vec![];
        for offer in &self.deals {
            let percent_off = match &req.security {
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
        req: ops::checkout::HandlerRequest<Self>,
    ) -> Result<ops::checkout::Response, api::ApiError> {
        let ops::checkout::Security::CsrfAndSession(csrf, shopper) = &req.security;
        same_page(shopper, csrf)?;
        let items = req.params.body.items.as_ref().iter();
        let Some(jars) = items.map(|item| item.quantity.get()).try_fold(0_i32, i32::checked_add) else {
            let refused = problem(StatusCode::UNPROCESSABLE_ENTITY, "the cart has too many jars");
            return Ok(ops::checkout::Response::UnprocessableEntity(refused));
        };
        let percent_off = match &req.params.body.promo_code {
            None => 0,
            Some(code) => match lock(&self.promos)?.get(code) {
                Some(promo) if promo.ends > honig::jiff::Timestamp::now() => promo.percent_off,
                _ => {
                    let refused = problem(StatusCode::UNPROCESSABLE_ENTITY, "the promo code is unknown or has expired");
                    return Ok(ops::checkout::Response::UnprocessableEntity(refused));
                }
            },
        };
        let Some(total) = total(&req.params.body, percent_off)? else {
            let refused = problem(StatusCode::UNPROCESSABLE_ENTITY, "the shop sells no such jar");
            return Ok(ops::checkout::Response::UnprocessableEntity(refused));
        };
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
        req: ops::list_orders::HandlerRequest<Self>,
    ) -> Result<ops::list_orders::Response, api::ApiError> {
        let account = match &req.security {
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
        req: ops::order_events::HandlerRequest<Self>,
    ) -> Result<ops::order_events::Response, api::ApiError> {
        let account = match req.security {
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
                        Ok(_) => {}
                        // A shopper too slow to keep up missed changes: the body ends, so the app reconnects and
                        // reads the orders again.
                        Err(_) => return None,
                    }
                }
            }
        });
        Ok(ops::order_events::Response::Ok(honig::Items::stream(own)))
    }
    // ANCHOR_END: order-events

    async fn cancel_order(
        &self,
        req: ops::cancel_order::HandlerRequest<Self>,
    ) -> Result<ops::cancel_order::Response, api::ApiError> {
        let account = match &req.security {
            ops::cancel_order::Security::CsrfAndSession(csrf, shopper) => &same_page(shopper, csrf)?.account,
            ops::cancel_order::Security::Account(account) => account,
        };
        let mut orders = lock(&self.orders)?;
        if orders.by_id.get(&req.params.order_id).is_none_or(|(owner, _)| owner != account) {
            return Ok(ops::cancel_order::Response::NotFound);
        }
        orders.by_id.remove(&req.params.order_id);
        Ok(ops::cancel_order::Response::NoContent)
    }

    async fn set_gift_note(
        &self,
        req: ops::set_gift_note::HandlerRequest<Self>,
    ) -> Result<ops::set_gift_note::Response, api::ApiError> {
        let account = match &req.security {
            ops::set_gift_note::Security::CsrfAndSession(csrf, shopper) => &same_page(shopper, csrf)?.account,
            ops::set_gift_note::Security::Account(account) => account,
        };
        if lock(&self.orders)?.by_id.get(&req.params.order_id).is_none_or(|(owner, _)| owner != account) {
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
        Err(api::ApiError::new(
            StatusCode::FORBIDDEN,
            &problem(StatusCode::FORBIDDEN, "the CSRF token is not the one of the session"),
        ))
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

    const CART: &str = r#"{"items": [{"sku": "ACA-0500", "quantity": 2}, {"sku": "CHE-0250", "quantity": 1}]}"#;

    #[test]
    fn a_total_loses_no_cent_and_a_price_is_a_decimal() {
        let cart: types::Cart = serde_json::from_str(CART).unwrap();
        assert_eq!(total(&cart, 0).unwrap().unwrap().as_str(), "25.30");
        assert_eq!(total(&cart, 10).unwrap().unwrap().as_str(), "22.77");
        let refused = serde_json::from_str::<types::Deal>(r#"{"name": "x", "price": "7,50", "percentOff": 10}"#);
        assert!(refused.is_err(), "a price that is no decimal does not decode");
    }

    /// The status and the body of the answer to `method` on `path`.
    async fn send(shop: Shop, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
        let mut request = honig::http::Request::builder().method(method).uri(path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.body(honig::Body::new(body.to_owned())).unwrap();
        let answer = api::Server::new(shop).into_service().handle(request).await;
        (answer.status().as_u16(), String::from_utf8_lossy(answer.body().bytes()).into_owned())
    }

    #[tokio::test]
    async fn an_ended_token_or_code_passes_no_more() {
        let past = honig::jiff::Timestamp::now() - honig::jiff::SignedDuration::from_secs(1);
        let orders = |shop| send(shop, "GET", "/orders", &[("authorization", "Bearer read")], "");
        let scopes = [AccountScope::OrdersRead];
        assert_eq!(orders(Shop::default().with_grant("read", "ann", &scopes)).await.0, 200);
        assert_eq!(orders(Shop::default().with_grant_until("read", "ann", &scopes, past)).await.0, 401);

        let form = [("content-type", "application/x-www-form-urlencoded")];
        let device = Grant::Device { user_code: "ABCD".to_owned(), scopes: vec![], member: None, expires: past };
        let shop = Shop::default();
        lock(&shop.grants).unwrap().insert(digest("device"), device);
        assert!(!shop.approve_device("ABCD", "ann").unwrap(), "no device waits for an ended code");
        lock(&shop.grants).unwrap().values_mut().for_each(|grant| match grant {
            Grant::Device { member, .. } => *member = Some("ann".to_owned()),
            Grant::Code { .. } | Grant::Refresh(_) => {}
        });
        let poll = "grant_type=urn:ietf:params:oauth:grant-type:device_code&device_code=device&client_id=shop-cli";
        let (status, body) = send(shop, "POST", "/oauth/token", &form, poll).await;
        assert_eq!((status, body.contains(r#""expired_token""#)), (400, true), "{body}");

        let pkce = honig::Pkce::from_verifier("verifier");
        let code = Grant::Code {
            client_id: "app".to_owned(),
            redirect_uri: "https://app.example.com/back".to_owned(),
            challenge: pkce.challenge,
            granted: Granted::new("ann".to_owned(), scopes.to_vec()),
            expires: past,
        };
        let shop = Shop::default();
        lock(&shop.grants).unwrap().insert(digest("code"), code);
        let exchange = "grant_type=authorization_code&code=code&code_verifier=verifier&client_id=app\
            &redirect_uri=https%3A%2F%2Fapp.example.com%2Fback";
        let (status, body) = send(shop, "POST", "/oauth/token", &form, exchange).await;
        assert_eq!((status, body.contains(r#""invalid_grant""#)), (400, true), "{body}");
    }
}
