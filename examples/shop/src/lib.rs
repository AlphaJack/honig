//! The honey shop: one host that serves two APIs from the modules that `cargo honig generate` writes. `internal.rs`
//! handles the internal API and `public.rs` the public one.

pub mod api;
mod internal;
mod public;

pub use public::Shopper;
/// A client for the shipping provider: a third module from `shipping.yaml`.
pub mod shipping;
pub mod telemetry;

use sha2::Digest as _;
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use api::internal::operations::StaffScope;
use api::public::operations::AccountScope;

/// The bearer token of the staff when the shop is given no other: see [`Shop::with_token`].
pub const TOKEN: &str = "secret";
/// The bearer token of a service that the shop deploys.
pub const SERVICE_TOKEN: &str = "service";

// ANCHOR: shop
/// The shop in memory. Each credential is stored as its SHA-256.
pub struct Shop {
    catalog: internal::Catalog,
    token: Option<String>,
    /// The tokens of the staff, from the device flow.
    staff: Mutex<BTreeMap<[u8; 32], Granted<StaffScope>>>,
    /// The jars in stock of each SKU.
    stock: Mutex<BTreeMap<String, i32>>,
    /// The label of each SKU.
    labels: Mutex<BTreeMap<String, Label>>,
    /// The ID of an account is its index.
    accounts: Mutex<Vec<public::StoredAccount>>,
    sessions: Mutex<BTreeMap<[u8; 32], public::Shopper>>,
    /// The tokens of the apps of others, from the authorization code flow.
    tokens: Mutex<BTreeMap<[u8; 32], Granted<AccountScope>>>,
    /// The codes, refresh tokens and device codes that the token endpoint accepts.
    grants: Mutex<BTreeMap<[u8; 32], public::Grant>>,
    /// How long a device waits between two polls, in seconds.
    poll_interval: i64,
    orders: Mutex<public::Orders>,
    /// The promo codes that checkout accepts.
    promos: Mutex<BTreeMap<String, public::Promo>>,
    /// Each status change of an order, with the account that placed it.
    events: tokio::sync::broadcast::Sender<(String, api::public::types::OrderStatusChange)>,
}
// ANCHOR_END: shop

/// Who a token belongs to and what it may do.
type Granted<S> = api::public::Granted<String, S>;

/// The title and the media type of the image of a label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub title: Option<String>,
    pub media: Option<String>,
}

impl Default for Shop {
    fn default() -> Self {
        Self {
            catalog: internal::Catalog::default(),
            token: None,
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
        }
    }
}

impl Shop {
    /// Sets the bearer token of the staff. Without it the token is [`TOKEN`].
    #[must_use]
    pub fn with_token(mut self, token: String) -> Self {
        self.token = Some(token);
        self
    }

    /// Adds the session `session` of `account`, with its CSRF token `csrf`.
    #[must_use]
    pub fn with_session(self, session: &str, csrf: &str, account: &str) -> Self {
        let shopper = public::Shopper { session: digest(session), account: account.to_owned(), csrf: digest(csrf) };
        self.sessions.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(shopper.session, shopper);
        self
    }

    /// Adds the token `token` of an app of others, which `account` gave `scopes`.
    #[must_use]
    pub fn with_grant(self, token: &str, account: &str, scopes: &[AccountScope]) -> Self {
        let granted = Granted { value: account.to_owned(), scopes: scopes.to_vec() };
        self.tokens.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(digest(token), granted);
        self
    }

    /// Adds the token `token` of the member of the staff `member`, with `scopes`.
    #[must_use]
    pub fn with_staff_token(self, token: &str, member: &str, scopes: &[StaffScope]) -> Self {
        let granted = Granted { value: member.to_owned(), scopes: scopes.to_vec() };
        self.staff.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(digest(token), granted);
        self
    }

    /// Adds the promo code `code`, which takes `percent_off` off the total until `ends`.
    #[must_use]
    pub fn with_promo(self, code: &str, percent_off: u8, ends: honig::jiff::Timestamp) -> Self {
        let promo = public::Promo { percent_off, ends };
        self.promos.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(code.to_owned(), promo);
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
        self.stock.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// The label of each SKU.
    pub fn labels(&self) -> BTreeMap<String, Label> {
        self.labels.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

fn digest(credential: &str) -> [u8; 32] {
    sha2::Sha256::digest(credential).into()
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, honig::ApiError> {
    mutex.lock().map_err(|_| unavailable("a lock is poisoned"))
}

/// The client gets a fixed message. The cause goes to the log.
fn unavailable(cause: impl std::fmt::Display) -> honig::ApiError {
    tracing::error!(%cause, "the shop failed");
    honig::ApiError::from(honig::Problem::new(
        honig::http::StatusCode::INTERNAL_SERVER_ERROR,
        "the shop is unavailable",
    ))
}
