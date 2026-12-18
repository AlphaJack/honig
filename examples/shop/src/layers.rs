// ANCHOR: router
//! The layers of the shop: one router of the internal API, built from named layers, and the attempt limit of the
//! public API.
//!
//! Inside the server a timeout and a rate limit. Outside CORS, a limit on every request and the address of the client behind a proxy.

use honig::ErrorResponses;
use honig::OperationRequest;
use honig::http::{HeaderValue, StatusCode, header};
use sha2::Digest as _;
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::Shop;
use crate::api::internal::{self as api, operations as ops, server::Credential, types};
use crate::api::public;
use axum::extract::ConnectInfo;

/// The catalog under its base path. A request passes the layers inside the server top to bottom. Of the layers
/// outside, the last one added runs first.
pub fn router(catalog: Arc<Shop>, settings: Settings) -> axum::Router {
    let server = api::Server::new(catalog)
        .operation_layer(tower::timeout::TimeoutLayer::new(Duration::from_secs(10)))
        .operation_layer(rate_limit(settings.store, settings.per_minute));
    let errors = server.errors();
    let service = server.into_service();
    axum::Router::new()
        .nest_service("/api/internal/v1", service)
        .layer(
            tower_http::cors::CorsLayer::new()
                .allow_origin([HeaderValue::from_static("https://shop.example.com")])
                .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]),
        )
        .layer(
            tower::ServiceBuilder::new()
                .layer(axum::error_handling::HandleErrorLayer::new(outer_error(errors)))
                .load_shed()
                .concurrency_limit(settings.in_flight),
        )
        .layer(client_ip(settings.proxies))
}

/// What `router` limits and whom it trusts.
pub struct Settings {
    /// Where `rate_limit` counts.
    pub store: Arc<dyn Store>,
    /// The cost that one sender may spend in a minute.
    pub per_minute: u32,
    /// The requests of every route that run at once. One more gets `503`.
    pub in_flight: usize,
    /// The addresses of your reverse proxies.
    pub proxies: Vec<IpAddr>,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { store: _, per_minute, in_flight, proxies } = self;
        f.debug_struct("Settings")
            .field("per_minute", per_minute)
            .field("in_flight", in_flight)
            .field("proxies", proxies)
            .finish_non_exhaustive()
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self { store: Arc::new(Memory::default()), per_minute: 600, in_flight: 512, proxies: vec![] }
    }
}
// ANCHOR_END: router
// ANCHOR: rate-limit
/// At most `per_minute` of cost per sender and minute. Past it the answer is `429` in the error schema.
pub fn rate_limit(
    store: Arc<dyn Store>,
    per_minute: u32,
) -> tower::filter::FilterLayer<
    impl Fn(api::OperationRequest<Shop>) -> Result<api::OperationRequest<Shop>, api::ApiError> + Clone,
> {
    tower::filter::FilterLayer::new(move |req: api::OperationRequest<Shop>| {
        if store.add(&sender(&req), cost(req.operation())) <= per_minute {
            return Ok(req);
        }
        Err(api::ApiError::new(StatusCode::TOO_MANY_REQUESTS, &types::Error::new("rate limit exceeded"))
            .with_header(header::RETRY_AFTER, HeaderValue::from_static("60")))
    })
}

/// Who sent a request, as `rate_limit` counts it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sender {
    /// The SHA-256 of the API key that it presented, so that the store keeps no key.
    Key([u8; 32]),
    /// The address of a sender without an API key, such as the warehouse with its client certificate.
    Address(Option<IpAddr>),
}

fn sender(req: &api::OperationRequest<Shop>) -> Sender {
    let key = api::server::credentials(req).into_iter().find_map(|credential| match credential {
        Credential::Bearer(key) | Credential::Staff(key) => Some(key),
        Credential::Warehouse => None,
    });
    match key {
        Some(key) => Sender::Key(sha2::Sha256::digest(key).into()),
        None => Sender::Address(req.extensions().get::<ClientIp>().map(|client| client.0)),
    }
}

/// The cost of a write.
pub const WRITE: u32 = 5;

/// What a request of `operation` costs: a write more than a query. The match lists every operation, so one added to
/// the description fails to compile here until you decide its cost.
const fn cost(operation: ops::Operation) -> u32 {
    match operation {
        ops::Operation::CreateProduct
        | ops::Operation::DeleteProduct
        | ops::Operation::PutProductPhoto
        | ops::Operation::ImportProducts
        | ops::Operation::PutLabel
        | ops::Operation::CreateExport
        | ops::Operation::AnswerQuestion
        | ops::Operation::ReportStock => WRITE,
        ops::Operation::ListProducts
        | ops::Operation::GetProduct
        | ops::Operation::ExportProducts
        | ops::Operation::StreamProductEvents
        | ops::Operation::GetProductPhoto => 1,
    }
}

/// Where `rate_limit` counts.
///
/// A replica that counts on its own lets the limit through once per replica, and a deploy resets it. In production keep the counts in a store that every replica shares, such as Redis.
pub trait Store: Send + Sync {
    /// Adds `cost` to what `sender` spent in the current minute and returns the sum.
    fn add(&self, sender: &Sender, cost: u32) -> u32;
}

/// The counts in memory, for one replica: the start of the current minute and what each sender spent in it.
#[derive(Debug, Default)]
pub struct Memory(Mutex<(Option<Instant>, BTreeMap<Sender, u32>)>);

impl Store for Memory {
    fn add(&self, sender: &Sender, cost: u32) -> u32 {
        let mut counts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (start, spent) = &mut *counts;
        if !start.is_some_and(|start| start.elapsed() < Duration::from_secs(60)) {
            *start = Some(Instant::now());
            spent.clear();
        }
        let total = spent.entry(sender.clone()).or_default();
        *total = total.saturating_add(cost);
        *total
    }
}
// ANCHOR_END: rate-limit
// ANCHOR: attempt-limit
/// At most `per_minute` attempts per address and minute. Past it the answer is `429`.
///
/// An attempt is a request of a public operation that checks a password or a code, or makes an account or a code. An
/// address that guesses passwords gets a few guesses a minute, and the shop spends few Argon2 hashes on it.
pub fn attempt_limit(
    store: Arc<dyn Store>,
    per_minute: u32,
) -> tower::filter::FilterLayer<
    impl Fn(public::OperationRequest<Shop>) -> Result<public::OperationRequest<Shop>, public::ApiError> + Clone,
> {
    tower::filter::FilterLayer::new(move |req: public::OperationRequest<Shop>| {
        let address = Sender::Address(req.extensions().get::<ClientIp>().map(|client| client.0));
        if !attempt(req.operation()) || store.add(&address, 1) <= per_minute {
            return Ok(req);
        }
        let problem = crate::problem(StatusCode::TOO_MANY_REQUESTS, "too many attempts");
        Err(public::ApiError::new(StatusCode::TOO_MANY_REQUESTS, &problem)
            .with_header(header::RETRY_AFTER, HeaderValue::from_static("60")))
    })
}

/// Whether a request of `operation` is an attempt.
///
/// The match lists every operation, so one added to the description fails to compile here until you decide.
const fn attempt(operation: public::operations::Operation) -> bool {
    use public::operations::Operation as Op;
    match operation {
        Op::Token | Op::AuthorizeDevice | Op::CreateAccount | Op::SignIn => true,
        Op::ListProducts
        | Op::GetProduct
        | Op::Authorize
        | Op::SignOut
        | Op::ListDeals
        | Op::Checkout
        | Op::ListOrders
        | Op::OrderEvents
        | Op::CancelOrder
        | Op::SetGiftNote
        | Op::SupportSocket => false,
    }
}
// ANCHOR_END: attempt-limit
// ANCHOR: outer-error
/// Answers the error of a layer outside the server, such as a full queue, in the error schema of the description, so
/// that a client decodes it as its typed error. It is `503`: the server itself did not answer.
fn outer_error(
    errors: ErrorResponses<ops::Operation>,
) -> impl Fn(tower::BoxError) -> std::future::Ready<api::Response> + Clone {
    move |e| std::future::ready(errors.response(StatusCode::SERVICE_UNAVAILABLE, e.to_string()))
}
// ANCHOR_END: outer-error

// ANCHOR: client-ip
/// The address of the client, behind your reverse proxies or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientIp(pub IpAddr);

/// Attaches the address of the client as a [`ClientIp`]: the address of the connection, or behind one of your reverse
/// proxies the one that it saw.
///
/// `proxies` are their addresses. The header counts only on a connection from one of them. The client is the last hop of
/// `X-Forwarded-For` that is no proxy of yours: every hop before it is text that the client itself may have sent.
pub fn client_ip(
    proxies: Vec<IpAddr>,
) -> tower::util::MapRequestLayer<impl Fn(axum::extract::Request) -> axum::extract::Request + Clone> {
    tower::util::MapRequestLayer::new(move |mut req: axum::extract::Request| {
        let connection = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|info| info.0.ip());
        let client = match connection {
            Some(proxy) if proxies.contains(&proxy) => {
                let forwarded = req.headers().get_all("x-forwarded-for").iter().filter_map(|value| value.to_str().ok());
                let mut hops =
                    forwarded.flat_map(|value| value.split(',')).filter_map(|hop| hop.trim().parse::<IpAddr>().ok());
                hops.rfind(|hop| !proxies.contains(hop))
            }
            connection => connection,
        };
        if let Some(client) = client {
            req.extensions_mut().insert(ClientIp(client));
        }
        req
    })
}
// ANCHOR_END: client-ip

// ANCHOR: count-by-operation
/// The requests of each operation, by its name.
pub type Counts = Arc<Mutex<BTreeMap<&'static str, u32>>>;

/// A tower layer for any Honig server: it counts the requests of each operation. `O` is the generated `Operation`
/// of the API that it serves, and the layer labels the count with its name.
pub fn count_by_operation<O: honig::Operation, V>(
    counts: Counts,
) -> tower::util::MapRequestLayer<impl Fn(OperationRequest<O, V>) -> OperationRequest<O, V> + Clone> {
    tower::util::MapRequestLayer::new(move |req: OperationRequest<O, V>| {
        // A count that a panic interrupted is still a count.
        let mut counts = counts.lock().unwrap_or_else(PoisonError::into_inner);
        *counts.entry(req.operation().name()).or_default() += 1;
        req
    })
}
// ANCHOR_END: count-by-operation
