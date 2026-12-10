//! The honey shop: one host that serves two APIs from the modules that `cargo honig generate` writes. `internal.rs`
//! handles the internal API and `public.rs` the public one.

pub mod api;
pub mod cli;
pub mod demo;
mod internal;
mod public;

pub use public::Shopper;
/// A client for the lab that certifies the honey: its certificates resume with range requests.
pub mod lab;
pub mod layers;
/// A client for the shipping provider: a third module from `shipping.yaml`.
pub mod shipping;
pub mod telemetry;
/// A client for the warehouse: a fourth module, from `warehouse.yaml` and the overlay that fixes it.
pub mod warehouse;
pub mod webhooks;

use sha2::Digest as _;
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use api::internal::operations::StaffScope;
use api::public::operations::AccountScope;
use std::sync::PoisonError;

/// The bearer token of the staff when the shop is given no other: see [`Shop::with_token`].
pub const TOKEN: &str = "secret";

// ANCHOR: shop
/// The shop in memory. Each credential is stored as its SHA-256.
pub struct Shop {
    catalog: internal::Catalog,
    token: Option<String>,
    /// The bearer token of a service of the shop. Without it no service token passes.
    service_token: Option<String>,
    /// The secret of the TLS terminator in front. Without it no client certificate passes.
    proxy_secret: Option<String>,
    /// The tokens of the staff, from the device flow.
    staff: Mutex<BTreeMap<[u8; 32], Expiring<Granted<StaffScope>>>>,
    /// The jars in stock of each SKU.
    stock: Mutex<BTreeMap<String, i32>>,
    /// The label of each SKU.
    labels: Mutex<BTreeMap<String, Label>>,
    /// The ID of an account is its index.
    accounts: Mutex<Vec<public::StoredAccount>>,
    sessions: Mutex<BTreeMap<[u8; 32], Shopper>>,
    /// The tokens of the apps of others, from the authorization code flow.
    tokens: Mutex<BTreeMap<[u8; 32], Expiring<Granted<AccountScope>>>>,
    /// The codes, refresh tokens and device codes that the token endpoint accepts.
    grants: Mutex<BTreeMap<[u8; 32], public::Grant>>,
    /// How long a device waits between two polls, in seconds.
    poll_interval: i64,
    orders: Mutex<public::Orders>,
    /// The promo codes that checkout accepts.
    promos: Mutex<BTreeMap<String, public::Promo>>,
    /// Each status change of an order, with the account that placed it.
    events: tokio::sync::broadcast::Sender<(String, api::public::types::OrderStatusChange)>,
    deals: Vec<public::Offer>,
}
// ANCHOR_END: shop

/// Who a token belongs to and what it may do.
type Granted<S> = api::public::Granted<String, S>;

/// A value and when it ends.
type Expiring<T> = (T, honig::jiff::Timestamp);

/// The value stored under `key` until it ends. An ended one is removed.
fn unexpired<T: Clone>(map: &mut BTreeMap<[u8; 32], Expiring<T>>, key: &[u8; 32]) -> Option<T> {
    if map.get(key).is_some_and(|(_, expires)| *expires <= honig::jiff::Timestamp::now()) {
        map.remove(key);
    }
    map.get(key).map(|(value, _)| value.clone())
}

/// The time `seconds` from now.
fn in_seconds(seconds: u32) -> honig::jiff::Timestamp {
    honig::jiff::Timestamp::now() + honig::jiff::SignedDuration::from_secs(seconds.into())
}

/// The title and the media type of the image of a label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    /// The title of the image.
    pub title: Option<String>,
    /// The media type of the image.
    pub media: Option<String>,
}

// The credentials stay out of logs.
impl std::fmt::Debug for Shop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shop").finish_non_exhaustive()
    }
}

impl Default for Shop {
    fn default() -> Self {
        Self {
            catalog: internal::Catalog::default(),
            token: None,
            service_token: None,
            proxy_secret: None,
            staff: Mutex::default(),
            stock: Mutex::default(),
            labels: Mutex::default(),
            accounts: Mutex::default(),
            sessions: Mutex::default(),
            tokens: Mutex::default(),
            grants: Mutex::default(),
            poll_interval: 5,
            orders: Mutex::default(),
            promos: Mutex::default(),
            events: tokio::sync::broadcast::channel(64).0,
            deals: Vec::new(),
        }
    }
}

impl Shop {
    /// Sets the bearer token of the staff. Without it the token is [`TOKEN`].
    #[must_use]
    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Sets the bearer token of a service of the shop: it may read and not write.
    #[must_use]
    pub fn with_service_token(mut self, token: impl Into<String>) -> Self {
        self.service_token = Some(token.into());
        self
    }

    /// Sets the secret that the TLS terminator in front sends in `X-Proxy-Secret` with the certificate it verified.
    #[must_use]
    pub fn with_proxy_secret(mut self, secret: impl Into<String>) -> Self {
        self.proxy_secret = Some(secret.into());
        self
    }

    /// Adds the session `session` of `account`, with its CSRF token `csrf`, for a day.
    #[must_use]
    pub fn with_session(self, session: &str, csrf: &str, account: &str) -> Self {
        self.with_session_until(session, csrf, account, in_seconds(public::SESSION_SECONDS))
    }

    /// Adds the session `session` of `account`, with its CSRF token `csrf`, that ends at `expires`.
    #[must_use]
    pub fn with_session_until(self, session: &str, csrf: &str, account: &str, expires: honig::jiff::Timestamp) -> Self {
        let shopper = Shopper { session: digest(session), account: account.to_owned(), csrf: digest(csrf), expires };
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner).insert(shopper.session, shopper);
        self
    }

    /// Adds the account of `email` with the stored hash `password_hash` of its password.
    #[must_use]
    pub fn with_account(self, email: honig::EmailStr, password_hash: String) -> Self {
        let account = public::StoredAccount { email, password_hash };
        self.accounts.lock().unwrap_or_else(PoisonError::into_inner).push(account);
        self
    }

    /// Adds the token `token` of an app of others, which `account` gave `scopes`, for an hour.
    #[must_use]
    pub fn with_grant(self, token: &str, account: &str, scopes: &[AccountScope]) -> Self {
        self.with_grant_until(token, account, scopes, in_seconds(public::TOKEN_SECONDS))
    }

    /// Adds the token `token` of an app of others, which `account` gave `scopes`, that ends at `expires`.
    #[must_use]
    pub fn with_grant_until(
        self,
        token: &str,
        account: &str,
        scopes: &[AccountScope],
        expires: honig::jiff::Timestamp,
    ) -> Self {
        let granted = Granted::new(account.to_owned(), scopes.to_vec());
        self.tokens.lock().unwrap_or_else(PoisonError::into_inner).insert(digest(token), (granted, expires));
        self
    }

    /// Adds the token `token` of the member of the staff `member`, with `scopes`, for an hour.
    #[must_use]
    pub fn with_staff_token(self, token: &str, member: &str, scopes: &[StaffScope]) -> Self {
        let granted = Granted::new(member.to_owned(), scopes.to_vec());
        let expires = in_seconds(public::TOKEN_SECONDS);
        self.staff.lock().unwrap_or_else(PoisonError::into_inner).insert(digest(token), (granted, expires));
        self
    }

    /// Adds the promo code `code`, which takes `percent_off` off the total until `ends`.
    #[must_use]
    pub fn with_promo(self, code: &str, percent_off: u8, ends: honig::jiff::Timestamp) -> Self {
        let promo = public::Promo { percent_off, ends };
        self.promos.lock().unwrap_or_else(PoisonError::into_inner).insert(code.to_owned(), promo);
        self
    }

    /// Offers `name` at `price`, with `anonymous` percent off for a visitor and `signed_in` for an account.
    #[must_use]
    pub fn with_deal(
        mut self,
        name: &str,
        price: honig::DecimalStr,
        anonymous: api::public::types::DealPercentOff,
        signed_in: api::public::types::DealPercentOff,
    ) -> Self {
        self.deals.push(public::Offer { name: name.to_owned(), price, anonymous, signed_in });
        self
    }

    /// Sets how long a device waits between two polls. Without it a device waits 5 seconds.
    #[must_use]
    pub const fn with_poll_interval(mut self, seconds: i64) -> Self {
        self.poll_interval = seconds;
        self
    }

    /// How many products the catalog has.
    pub fn count(&self) -> usize {
        self.catalog.count()
    }

    /// The jars in stock of each SKU.
    pub fn stock(&self) -> BTreeMap<String, i32> {
        self.stock.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The label of each SKU.
    pub fn labels(&self) -> BTreeMap<String, Label> {
        self.labels.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

fn digest(credential: &str) -> [u8; 32] {
    sha2::Sha256::digest(credential).into()
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, honig::ApiError> {
    mutex.lock().map_err(unavailable)
}

/// The client gets a fixed message. The cause goes to the log.
fn unavailable(cause: impl std::fmt::Display) -> honig::ApiError {
    tracing::error!(%cause, "the shop failed");
    honig::ApiError::new(
        honig::http::StatusCode::INTERNAL_SERVER_ERROR,
        &api::public::types::Error::new("the shop is unavailable"),
    )
}

/// An amount of euros in whole cents: `"7.50"` is 750. More than two decimal places is an error, so the code calculates
/// in integers and the limit is the shop's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cents(pub i64);

impl std::str::FromStr for Cents {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (sign, digits) = text.strip_prefix('-').map_or((1, text), |rest| (-1, rest));
        let (euros, cents) = digits.split_once('.').unwrap_or((digits, "0"));
        let number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        if !number(euros) || !number(cents) {
            return Err("an amount is a decimal number");
        }
        if cents.len() > 2 {
            return Err("an amount has at most two decimal places");
        }
        let euros: i64 = euros.parse().map_err(|_overflow| "the amount is too large")?;
        let cents: i64 = format!("{cents:0<2}").parse().map_err(|_not_digits| "an amount is a decimal number")?;
        euros
            .checked_mul(100)
            .and_then(|e| e.checked_add(cents))
            .map(|c| Self(sign * c))
            .ok_or("the amount is too large")
    }
}

impl std::fmt::Display for Cents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        write!(f, "{sign}{}.{:02}", (self.0 / 100).abs(), (self.0 % 100).abs())
    }
}

impl serde::Serialize for Cents {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for Cents {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}
