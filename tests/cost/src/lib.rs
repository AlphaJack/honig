//! The cost of a request, in one place: each kind of path as a generated server and a hand-rolled axum baseline, the
//! request of each size, how one request is served, timed and counted, and the budget of each kind. Both serve in the
//! process through `oneshot`, so no socket or other process adds noise.
//!
//! - `tests/e2e/tests/allocations.rs`: no kind allocates more than `max_allocs` times its baseline at each of
//!   [`BENCH_SIZES`].
//! - `tests/e2e/benches/time.rs`: no kind needs more than `max_time` times its baseline in a release build at three of
//!   them, nor much more at one.
//! - `roundtrip.rs` with `tests/e2e/tests/allocations.rs`: the same from the generated client through the generated
//!   server and back, against a hand-rolled client and server.
//! - `roundtrip.rs` with `tests/e2e/benches/roundtrip.rs`: the time of the generated client against a hand-rolled one,
//!   both sending to the hand-rolled server.
//! - `tests/e2e/benches/memory.rs`: no kind keeps more peak heap than its limit at 1 MiB and 32 MiB.

use honig::Blob;
use std::convert::Infallible;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes, HttpBody};
use axum::extract::Multipart;
use axum::http::{Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use bench_support::counting;
use bench_support::results::Results;
use bench_support::table::{self, Column, Table};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use tower::{Service, ServiceExt};

pub mod roundtrip;

use e2e::{
    v32_download as dl, v32_multipart as mp, v32_sse_items as sse, v32_uploads as up, v32_validation as val,
    v32_xml as xml,
};

/// The payload of every path in bytes, set before the routers serve.
pub static SIZE: AtomicUsize = AtomicUsize::new(0);
/// The chunks of a download and the frames of a request body: 64 KiB, as a socket delivers them.
pub const FRAME: usize = 64 << 10;
/// About the bytes of one SSE or JSON Lines item on the wire.
const ITEM: usize = 32;
/// The bytes of items that one chunk of a hand-rolled feed gathers when they are ready, as the generated side does.
const READY_BYTES: usize = 16 << 10;
/// About the bytes of one manifest entry in JSON.
const ENTRY: usize = 26;
/// The largest body either side accepts: above the largest size.
const LIMIT: usize = 64 << 20;

fn size() -> usize {
    SIZE.load(Ordering::Relaxed)
}

fn chunks() -> impl Iterator<Item = Vec<u8>> + Send {
    let n = size();
    (0..n.div_ceil(FRAME)).map(move |i| vec![7; FRAME.min(n - i * FRAME)])
}

fn hive(i: usize) -> sse::api::types::HiveEvent {
    sse::api::types::HiveEvent { hive: format!("t{i}"), jars: i64::try_from(i).unwrap_or_default() }
}

fn items() -> usize {
    (size() / ITEM).max(1)
}

/// The entries of the manifest at [`SIZE`]: one photo path each.
pub fn manifest() -> Vec<String> {
    (0..(size() / ENTRY).max(1)).map(|i| format!("photos/product-{i:08}.jpg")).collect()
}

/// Eight sections in one query parameter. The same at every size: it measures the parameter, not a body.
const SECTIONS: &str = "/dl/exports/x/sections?names=summary,photos,prices,stock,orders,returns,reviews,shipping";

fn unused<T>() -> std::future::Ready<Result<T, mp::api::ApiError>> {
    std::future::ready(Err(mp::api::ApiError::from(mp::api::Problem::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "not in the sweep",
    ))))
}

struct Scans;

impl mp::api::Api for Scans {
    fn upload(
        &self,
        _: mp::api::operations::upload::HandlerRequest,
    ) -> impl Future<Output = Result<mp::api::operations::upload::Response, mp::api::ApiError>> + Send {
        unused()
    }
    fn put_icon(
        &self,
        _: mp::api::operations::put_icon::HandlerRequest,
    ) -> impl Future<Output = Result<mp::api::operations::put_icon::Response, mp::api::ApiError>> + Send {
        unused()
    }
    fn upload_scan(
        &self,
        req: mp::api::operations::upload_scan::HandlerRequest,
    ) -> impl Future<Output = Result<mp::api::operations::upload_scan::Response, mp::api::ApiError>> + Send {
        std::hint::black_box(req.params.body.scan.bytes.len());
        std::future::ready(Ok(mp::api::operations::upload_scan::Response::NoContent))
    }
    fn deploy(
        &self,
        _: mp::api::operations::deploy::HandlerRequest,
    ) -> impl Future<Output = Result<mp::api::operations::deploy::Response, mp::api::ApiError>> + Send {
        unused()
    }
}

struct Files;

impl up::api::Api for Files {
    async fn put_file(
        &self,
        req: up::api::operations::put_file::HandlerRequest,
    ) -> Result<up::api::operations::put_file::Response, up::api::ApiError> {
        let mut body = req.params.body;
        let (mut bytes, mut chunks) = (0, 0);
        while let Some(chunk) = body.next().await {
            bytes += chunk?.len();
            chunks += 1;
        }
        let bytes = i64::try_from(bytes).unwrap_or_default();
        Ok(up::api::operations::put_file::Response::Ok(up::api::types::PutFileOk { bytes, chunks }))
    }
}

struct Exports;

impl dl::api::Api for Exports {
    fn get_export(
        &self,
        _: dl::api::operations::get_export::HandlerRequest,
    ) -> impl Future<Output = Result<dl::api::operations::get_export::Response, dl::api::ApiError>> + Send {
        let blob = Blob::stream(futures_util::stream::iter(chunks()));
        std::future::ready(Ok(dl::api::operations::get_export::Response::Ok(blob)))
    }
    fn get_manifest(
        &self,
        _: dl::api::operations::get_manifest::HandlerRequest,
    ) -> impl Future<Output = Result<dl::api::operations::get_manifest::Response, dl::api::ApiError>> + Send {
        std::future::ready(Ok(dl::api::operations::get_manifest::Response::Ok {
            body: manifest(),
            etag: None,
            last_modified: None,
        }))
    }
    fn replace_manifest(
        &self,
        req: dl::api::operations::replace_manifest::HandlerRequest,
    ) -> impl Future<Output = Result<dl::api::operations::replace_manifest::Response, dl::api::ApiError>> + Send {
        std::hint::black_box(req.params.body.len());
        std::future::ready(Ok(dl::api::operations::replace_manifest::Response::NoContent))
    }
    fn count_sections(
        &self,
        req: dl::api::operations::count_sections::HandlerRequest,
    ) -> impl Future<Output = Result<dl::api::operations::count_sections::Response, dl::api::ApiError>> + Send {
        std::hint::black_box(req.params.names.len());
        std::future::ready(Ok(dl::api::operations::count_sections::Response::NoContent))
    }
    fn get_thumbnail(
        &self,
        _: dl::api::operations::get_thumbnail::HandlerRequest,
    ) -> impl Future<Output = Result<dl::api::operations::get_thumbnail::Response, dl::api::ApiError>> + Send {
        unused()
    }
}

struct Hives;

impl sse::api::Api for Hives {
    fn hive_stream(
        &self,
        _: sse::api::operations::hive_stream::HandlerRequest,
    ) -> impl Future<Output = Result<sse::api::operations::hive_stream::Response, sse::api::ApiError>> + Send {
        let items = sse::api::Items::stream(futures_util::stream::iter((0..items()).map(hive)));
        std::future::ready(Ok(sse::api::operations::hive_stream::Response::Ok(items)))
    }
    fn hive_lines(
        &self,
        _: sse::api::operations::hive_lines::HandlerRequest,
    ) -> impl Future<Output = Result<sse::api::operations::hive_lines::Response, sse::api::ApiError>> + Send {
        let items = sse::api::Items::stream(futures_util::stream::iter((0..items()).map(hive)));
        std::future::ready(Ok(sse::api::operations::hive_lines::Response::Ok(items)))
    }
    fn hive_updates(
        &self,
        _: sse::api::operations::hive_updates::HandlerRequest,
    ) -> impl Future<Output = Result<sse::api::operations::hive_updates::Response, sse::api::ApiError>> + Send {
        unused()
    }
    fn support_stream(
        &self,
        _: sse::api::operations::support_stream::HandlerRequest,
    ) -> impl Future<Output = Result<sse::api::operations::support_stream::Response, sse::api::ApiError>> + Send {
        unused()
    }
    fn hive_batch(
        &self,
        _: sse::api::operations::hive_batch::HandlerRequest,
    ) -> impl Future<Output = Result<sse::api::operations::hive_batch::Response, sse::api::ApiError>> + Send {
        unused()
    }
    fn hive_top(
        &self,
        _: sse::api::operations::hive_top::HandlerRequest,
    ) -> impl Future<Output = Result<sse::api::operations::hive_top::Response, sse::api::ApiError>> + Send {
        unused()
    }
}

struct Shipments;

impl xml::api::Api for Shipments {
    fn error_response(rejection: xml::api::RejectedRequest) -> xml::api::Response {
        rejection.json(&xml::api::types::Problem::new(rejection.message()))
    }

    fn create_shipment(
        &self,
        req: xml::api::operations::create_shipment::HandlerRequest,
    ) -> impl Future<Output = Result<xml::api::operations::create_shipment::Response, xml::api::ApiError>> + Send {
        std::future::ready(Ok(xml::api::operations::create_shipment::Response::Created(req.params.body)))
    }

    fn list_parcels(
        &self,
        _: xml::api::operations::list_parcels::HandlerRequest,
    ) -> impl Future<Output = Result<xml::api::operations::list_parcels::Response, xml::api::ApiError>> + Send {
        unused()
    }

    fn label_parcels(
        &self,
        _: xml::api::operations::label_parcels::HandlerRequest,
    ) -> impl Future<Output = Result<xml::api::operations::label_parcels::Response, xml::api::ApiError>> + Send {
        unused()
    }

    fn get_shipment(
        &self,
        _: xml::api::operations::get_shipment::HandlerRequest,
    ) -> impl Future<Output = Result<xml::api::operations::get_shipment::Response, xml::api::ApiError>> + Send {
        unused()
    }
}

fn not_here<T>() -> std::future::Ready<Result<T, val::api::ApiError>> {
    std::future::ready(Err(val::api::ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        &val::api::types::Refusal::new("not in the sweep"),
    )))
}

struct Members;

impl val::api::Api for Members {
    fn error_response(rejection: val::api::RejectedRequest) -> val::api::Response {
        rejection.response()
    }

    fn create_customer(
        &self,
        _: val::api::operations::create_customer::HandlerRequest,
    ) -> impl Future<Output = Result<val::api::operations::create_customer::Response, val::api::ApiError>> + Send {
        not_here()
    }
    fn get_mode(
        &self,
        _: val::api::operations::get_mode::HandlerRequest,
    ) -> impl Future<Output = Result<val::api::operations::get_mode::Response, val::api::ApiError>> + Send {
        not_here()
    }
    fn create_shipment(
        &self,
        _: val::api::operations::create_shipment::HandlerRequest,
    ) -> impl Future<Output = Result<val::api::operations::create_shipment::Response, val::api::ApiError>> + Send {
        not_here()
    }
    fn login(
        &self,
        _: val::api::operations::login::HandlerRequest,
    ) -> impl Future<Output = Result<val::api::operations::login::Response, val::api::ApiError>> + Send {
        not_here()
    }
    fn add_customer(
        &self,
        _: val::api::operations::add_customer::HandlerRequest,
    ) -> impl Future<Output = Result<val::api::operations::add_customer::Response, val::api::ApiError>> + Send {
        std::future::ready(Ok(val::api::operations::add_customer::Response::Created))
    }
    fn add_badge(
        &self,
        _: val::api::operations::add_badge::HandlerRequest,
    ) -> impl Future<Output = Result<val::api::operations::add_badge::Response, val::api::ApiError>> + Send {
        not_here()
    }
    fn add_closed(
        &self,
        _: val::api::operations::add_closed::HandlerRequest,
    ) -> impl Future<Output = Result<val::api::operations::add_closed::Response, val::api::ApiError>> + Send {
        not_here()
    }
    fn place_order(
        &self,
        req: val::api::operations::place_order::HandlerRequest,
    ) -> impl Future<Output = Result<val::api::operations::place_order::Response, val::api::ApiError>> + Send {
        std::hint::black_box(req.params.body.lines.len());
        std::future::ready(Ok(val::api::operations::place_order::Response::Created))
    }
}

/// The generated servers, each under the prefix of its fixture.
pub fn generated() -> Router {
    let mp_service = mp::api::Server::new(Scans).max_body_bytes(LIMIT).into_service();
    let up_service = up::api::Server::new(Files).max_body_bytes(LIMIT).into_service();
    let dl_service = dl::api::Server::new(Exports).max_body_bytes(LIMIT).into_service();
    let sse_service = sse::api::Server::new(Hives).max_body_bytes(LIMIT).into_service();
    let xml_service = xml::api::Server::new(Shipments).max_body_bytes(LIMIT).into_service();
    let val_service = val::api::Server::new(Members).max_body_bytes(LIMIT).into_service();
    Router::new()
        .nest_service("/mp", mp_service)
        .nest_service("/up", up_service)
        .nest_service("/dl", dl_service)
        .nest_service("/sse", sse_service)
        .nest_service("/xml", xml_service)
        .nest_service("/val", val_service)
}

async fn baseline_scan(mut form: Multipart) -> StatusCode {
    let mut scanned = false;
    while let Ok(Some(field)) = form.next_field().await {
        let scan = field.name() == Some("scan");
        scanned |= scan;
        let Ok(data) = field.bytes().await else { return StatusCode::BAD_REQUEST };
        if scan {
            let Ok(raw) = encodify::base64::MIME.decode(&data) else { return StatusCode::BAD_REQUEST };
            std::hint::black_box(raw.len());
        }
    }
    // `scan` is required.
    if !scanned {
        return StatusCode::BAD_REQUEST;
    }
    StatusCode::NO_CONTENT
}

async fn baseline_put(body: Body) -> Response {
    let mut stream = body.into_data_stream();
    let (mut bytes, mut chunks) = (0, 0);
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else { return StatusCode::PAYLOAD_TOO_LARGE.into_response() };
        bytes += chunk.len();
        chunks += 1;
    }
    json(&serde_json::json!({"bytes": bytes, "chunks": chunks}))
}

async fn baseline_export() -> Response {
    let body = Body::from_stream(futures_util::stream::iter(chunks().map(Ok::<_, std::io::Error>)));
    ([(header::CONTENT_TYPE, "application/zip")], body).into_response()
}

async fn baseline_manifest() -> Response {
    json(&manifest())
}

/// `value` as a JSON body, written by the SIMD codec that the generated side uses.
fn json<T: serde::Serialize>(value: &T) -> Response {
    let Ok(body) = sonic_rs::to_vec(value) else { return StatusCode::INTERNAL_SERVER_ERROR.into_response() };
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

/// A JSON request body, decoded by the SIMD codec that the generated side uses. `None` when it is not JSON.
fn json_body<T: serde::de::DeserializeOwned>(headers: &axum::http::HeaderMap, body: &[u8]) -> Option<T> {
    let content_type = headers.get(header::CONTENT_TYPE)?.to_str().ok()?;
    let json = content_type.split(';').next()?.trim().eq_ignore_ascii_case("application/json");
    json.then(|| sonic_rs::from_slice(body).ok()).flatten()
}

/// The `names` of the query, split at commas and each percent-decoded, as a careful hand-written server does.
async fn baseline_sections(axum::extract::RawQuery(query): axum::extract::RawQuery) -> StatusCode {
    let Some(list) = query.as_deref().and_then(|q| q.split('&').find_map(|pair| pair.strip_prefix("names="))) else {
        return StatusCode::BAD_REQUEST;
    };
    let names: Vec<String> = list.split(',').map(decoded).collect();
    std::hint::black_box(names);
    StatusCode::NO_CONTENT
}

/// One percent-encoded item. Most have no escape and are copied as they are.
fn decoded(item: &str) -> String {
    if !item.contains(['%', '+']) {
        return item.to_owned();
    }
    let pairs: Vec<(String, String)> = serde_urlencoded::from_str(&format!("v={item}")).unwrap_or_default();
    pairs.into_iter().next().unwrap_or_default().1
}

async fn baseline_replace(headers: axum::http::HeaderMap, body: Bytes) -> StatusCode {
    let Some(names) = json_body::<Vec<String>>(&headers, &body) else { return StatusCode::BAD_REQUEST };
    std::hint::black_box(names.len());
    StatusCode::NO_CONTENT
}

/// A feed of the items as `content_type`: the items already produced go out as one chunk, each written by `item`
/// after `before` and followed by `after`.
fn feed(content_type: &'static str, before: &'static [u8], after: &'static [u8]) -> Response {
    let mut hives = futures_util::stream::iter((0..items()).map(hive));
    let chunks = futures_util::stream::poll_fn(move |cx| {
        let mut chunk = Vec::new();
        while chunk.len() < READY_BYTES {
            match hives.poll_next_unpin(cx) {
                std::task::Poll::Ready(Some(h)) => {
                    chunk.extend_from_slice(before);
                    if let Err(e) = sonic_rs::to_writer(&mut chunk, &h) {
                        return std::task::Poll::Ready(Some(Err(e)));
                    }
                    chunk.extend_from_slice(after);
                }
                std::task::Poll::Pending if chunk.is_empty() => return std::task::Poll::Pending,
                // The items ended, or the next is not ready: what is gathered goes now.
                std::task::Poll::Ready(None) | std::task::Poll::Pending => break,
            }
        }
        std::task::Poll::Ready((!chunk.is_empty()).then_some(Ok(chunk)))
    });
    ([(header::CONTENT_TYPE, content_type)], Body::from_stream(chunks)).into_response()
}

async fn baseline_events() -> Response {
    feed("text/event-stream", b"data: ", b"\n\n")
}

async fn baseline_lines() -> Response {
    feed("application/jsonl", b"", b"\n")
}

/// The `sh:shipment` root, its namespace declared on it, as the generated side writes it.
#[derive(Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename = "sh:shipment")]
pub struct Shipment {
    /// The URI of the `sh` prefix.
    #[serde(rename = "@xmlns:sh")]
    pub namespace: String,
    /// The `id` attribute.
    #[serde(rename = "@id")]
    pub id: i64,
    /// Who receives it.
    pub recipient: String,
    /// Its parcels, wrapped in one element.
    pub parcels: Parcels,
}

/// The `parcels` element around each `parcel`.
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct Parcels {
    /// Each `parcel` element.
    #[serde(default)]
    pub parcel: Vec<Parcel>,
}

/// One parcel of a shipment.
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct Parcel {
    /// Its label.
    pub name: String,
    /// Its weight, when known.
    pub grams: Option<i64>,
}

async fn baseline_book(body: Bytes) -> Response {
    let Some(shipment) = std::str::from_utf8(&body).ok().and_then(|s| quick_xml::de::from_str::<Shipment>(s).ok())
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(xml) = quick_xml::se::to_string(&shipment) else { return StatusCode::INTERNAL_SERVER_ERROR.into_response() };
    let out = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>{xml}");
    (StatusCode::CREATED, [(header::CONTENT_TYPE, "application/xml")], out).into_response()
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Tier {
    Standard,
    Gold,
}

#[derive(serde::Deserialize)]
struct Member {
    name: String,
    age: Option<i64>,
    tier: Tier,
}

/// What the `Customer` schema asks of the fields that the form sends: `name` 2 to 10 characters from an uppercase letter,
/// `age` from 0 below 150 and `tier` one of its values. The generated side checks them all.
async fn baseline_member(axum::Form(m): axum::Form<Member>) -> StatusCode {
    static NAME: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = NAME.get_or_init(|| regex::Regex::new(r"^\p{Lu}").expect("a valid pattern"));
    let name_ok = (2..=10).contains(&m.name.chars().count()) && pattern.is_match(&m.name);
    if !name_ok || m.age.is_some_and(|a| !(0..150).contains(&a)) {
        return StatusCode::BAD_REQUEST;
    }
    std::hint::black_box((m.name, m.age, matches!(m.tier, Tier::Standard | Tier::Gold)));
    StatusCode::CREATED
}

#[derive(serde::Deserialize)]
struct Order {
    buyer: Buyer,
    lines: Vec<OrderLine>,
}

#[derive(serde::Deserialize)]
struct Buyer {
    name: String,
    address: Address,
}

#[derive(serde::Deserialize)]
struct Address {
    street: String,
    postcode: String,
}

#[derive(serde::Deserialize)]
struct OrderLine {
    sku: String,
    quantity: i64,
    price: Money,
    tags: Option<Vec<String>>,
}

#[derive(serde::Deserialize)]
struct Money {
    cents: i64,
    currency: Currency,
}

#[derive(serde::Deserialize)]
enum Currency {
    #[serde(rename = "EUR")]
    Eur,
    #[serde(rename = "USD")]
    Usd,
}

/// The problem that refuses a request, as RFC 9457 and the generated side write it.
#[derive(serde::Serialize)]
struct Problem {
    r#type: &'static str,
    title: &'static str,
    status: u16,
    detail: String,
    errors: [ProblemError; 1],
}

/// Where in the body and why.
#[derive(serde::Serialize)]
struct ProblemError {
    detail: String,
    pointer: String,
}

/// The first check of the `Order` schema that fails, in the order of the body: where and why. `None` when all pass.
fn order_violation(order: &Order) -> Option<(String, String)> {
    static POSTCODE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static SKU: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let postcode = POSTCODE.get_or_init(|| regex::Regex::new("^[0-9]{5}$").expect("a valid pattern"));
    let sku = SKU.get_or_init(|| regex::Regex::new("^[A-Z]{3}-[0-9]{4}$").expect("a valid pattern"));
    let found = order.buyer.name.chars().count();
    if found < 1 {
        return Some(("/buyer/name".to_owned(), format!("at least 1 characters required, found {found}")));
    }
    if !postcode.is_match(&order.buyer.address.postcode) {
        return Some(("/buyer/address/postcode".to_owned(), "does not match `^[0-9]{5}$`".to_owned()));
    }
    for (i, line) in order.lines.iter().enumerate() {
        if !sku.is_match(&line.sku) {
            return Some((format!("/lines/{i}/sku"), "does not match `^[A-Z]{3}-[0-9]{4}$`".to_owned()));
        }
        if line.quantity < 1 {
            return Some((format!("/lines/{i}/quantity"), "is less than the minimum 1".to_owned()));
        }
        if line.price.cents < 0 {
            return Some((format!("/lines/{i}/price/cents"), "is less than the minimum 0".to_owned()));
        }
        if let Some(found) = line.tags.as_ref().map(Vec::len).filter(|&n| n > 3) {
            return Some((format!("/lines/{i}/tags"), format!("at most 3 items allowed, found {found}")));
        }
    }
    None
}

/// An order checked as the `Order` schema asks: a `name` of a character at least, a postcode of five digits and lines
/// of a SKU of three uppercase letters and four digits, a `quantity` of 1 at least, `cents` of 0 at least and at most
/// three `tags`. The first check that fails is refused with a problem, as the generated side does.
async fn baseline_order(headers: axum::http::HeaderMap, body: Bytes) -> Response {
    let Some(order) = json_body::<Order>(&headers, &body) else { return StatusCode::BAD_REQUEST.into_response() };
    let Some((pointer, why)) = order_violation(&order) else {
        let currency = order.lines.first().map(|l| matches!(l.price.currency, Currency::Eur | Currency::Usd));
        std::hint::black_box((order.buyer.address.street, currency));
        return StatusCode::CREATED.into_response();
    };
    let problem = Problem {
        r#type: "about:blank",
        title: "Bad Request",
        status: 400,
        detail: format!("/body{pointer}: {why}"),
        errors: [ProblemError { detail: why, pointer: format!("#{pointer}") }],
    };
    let Ok(body) = sonic_rs::to_vec(&problem) else { return StatusCode::INTERNAL_SERVER_ERROR.into_response() };
    (StatusCode::BAD_REQUEST, [(header::CONTENT_TYPE, "application/problem+json")], body).into_response()
}

/// The hand-rolled baselines on the same paths, nested under the same prefixes: nesting costs axum a few allocations.
pub fn baseline() -> Router {
    Router::new()
        .nest("/mp", Router::new().route("/scans", post(baseline_scan)))
        .nest("/up", Router::new().route("/files/{name}", put(baseline_put)))
        .nest(
            "/dl",
            Router::new()
                .route("/exports/{id}", get(baseline_export))
                .route("/exports/{id}/manifest", get(baseline_manifest).put(baseline_replace))
                .route("/exports/{id}/sections", get(baseline_sections)),
        )
        .nest(
            "/sse",
            Router::new().route("/hives/stream", get(baseline_events)).route("/hives/lines", get(baseline_lines)),
        )
        .nest("/xml", Router::new().route("/shipments", post(baseline_book)))
        .nest(
            "/val",
            Router::new().route("/customers/import", post(baseline_member)).route("/orders", post(baseline_order)),
        )
        .layer(axum::extract::DefaultBodyLimit::max(LIMIT))
}

/// A service that answers a request in the process: an axum router, or a generated server alone.
pub trait Serves:
    Service<Request<Body>, Response = axum::http::Response<Self::Body>, Error = Infallible, Future: Send> + Clone
{
    /// The body of its response.
    type Body: HttpBody<Data = Bytes> + Unpin;
}

impl<S, B> Serves for S
where
    S: Service<Request<Body>, Response = axum::http::Response<B>, Error = Infallible, Future: Send> + Clone,
    B: HttpBody<Data = Bytes> + Unpin,
{
    type Body = B;
}

/// The generated server of `json_get` alone, its baseline and its path. No axum router is in front of the generated
/// server: against `json_get`, it shows how much of the time the router takes.
pub fn bare(size: usize) -> (impl Serves, Router, Path) {
    SIZE.store(size, Ordering::Relaxed);
    let generated = dl::api::Server::new(Exports).max_body_bytes(LIMIT).into_service();
    let baseline = Router::new().route("/exports/{id}/manifest", get(baseline_manifest));
    let path = Path {
        name: "json_get_bare",
        method: "GET",
        uri: "/exports/x/manifest",
        content_type: "",
        accept: "application/json",
        body: Bytes::new(),
        max_allocs: [1.0; BENCH_SIZES.len()],
        max_time: [1.8, 1.3, 1.15, 1.15],
        streamed: false,
        refused: false,
    };
    (generated, baseline, path)
}

/// A request body of `n` bytes for the upload.
pub fn upload_body(n: usize) -> Bytes {
    (0..n).map(|i| u8::try_from(i * 31 % 251).unwrap_or_default()).collect::<Vec<u8>>().into()
}

/// A multipart body whose `scan` part is `n` bytes in base64, broken into MIME lines.
pub fn scan_body(n: usize) -> Bytes {
    scan_form(&upload_body(n))
}

/// A multipart body whose `scan` part is `raw` in base64, broken into MIME lines.
pub fn scan_form(raw: &[u8]) -> Bytes {
    // Each line ends in CRLF, the last one too: the CRLF of the closing delimiter.
    let lines = encodify::base64::MIME.encode(raw);
    let mut body =
        b"--XyZ\r\nContent-Disposition: form-data; name=\"scan\"\r\nContent-Transfer-Encoding: base64\r\n\r\n".to_vec();
    body.extend_from_slice(lines.as_bytes());
    body.extend_from_slice(b"--XyZ--\r\n");
    body.into()
}

/// The content type of [`scan_body`].
pub const SCAN_TYPE: &str = "multipart/form-data; boundary=XyZ";

/// About the bytes of one parcel in the XML of a shipment.
pub const PARCEL: usize = 64;

/// A shipment in XML of about `n` bytes: its parcels grow with it.
pub fn shipment_body(n: usize) -> Bytes {
    let parcels: String = (0..(n / PARCEL).max(1))
        .map(|i| format!("<parcel><name>Parcel {i}</name><grams>{}</grams></parcel>", 1900 + i % 100))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><sh:shipment xmlns:sh=\"https://example.com/shipments\" id=\"1\">\
         <recipient>Anne</recipient><parcels>{parcels}</parcels></sh:shipment>"
    )
    .into()
}

/// The manifest in JSON: a body of about `n` bytes.
pub fn manifest_body() -> Bytes {
    serde_json::to_vec(&manifest()).unwrap_or_default().into()
}

/// About the bytes of one line of an order in JSON.
const ORDER_LINE: usize = 100;

/// An order in JSON of about `n` bytes: its lines grow with it. With `refused`, the last line orders none.
pub fn order_body(n: usize, refused: bool) -> Bytes {
    let count = (n / ORDER_LINE).max(1);
    let lines: Vec<String> = (0..count)
        .map(|i| {
            let quantity = if refused && i + 1 == count { 0 } else { 1 + i % 5 };
            let (sku, cents) = (i % 10_000, 1900 + i % 100);
            format!(
                r#"{{"sku":"SKU-{sku:04}","quantity":{quantity},"price":{{"cents":{cents},"currency":"EUR"}},"tags":["gift","fragile"]}}"#
            )
        })
        .collect();
    let buyer = r#"{"name":"Anne","address":{"street":"1 Market Square","postcode":"10115"}}"#;
    format!(r#"{{"buyer":{buyer},"lines":[{}]}}"#, lines.join(",")).into()
}

/// A form of a member: it is small whatever the size.
pub fn member_body() -> Bytes {
    Bytes::from_static(b"name=Alice&age=30&tier=gold")
}

/// The sizes that both benches check every kind at. A kind keeps one budget across them.
pub const BENCH_SIZES: [usize; 4] = [256, 2 << 10, 16 << 10, 1 << 20];

/// The table that a bench prints, per kind of path and size.
///
/// It shows what the generated side (`head`), its baseline (`base`) and, with `main`, the generated side on `main`
/// measured, as wide as `sample`, the ratio of the first two, the budget of the kind and whether it passes.
pub fn bench_table(head: &'static str, base: &'static str, main: Option<&'static str>, sample: &str) -> Table {
    let sizes = BENCH_SIZES.map(table::kib);
    let widest_size = sizes.iter().max_by_key(|s| s.len()).map_or("", String::as_str);
    let widest_path = paths(BENCH_SIZES[0]).iter().map(|p| p.name.len()).max().unwrap_or_default();
    let main = main.map(|m| Column::right(m, sample));
    let columns = [Column::left("request", widest_path), Column::right("size_KiB", widest_size)]
        .into_iter()
        .chain([Column::right(head, sample), Column::right(base, sample)])
        .chain(main)
        .chain([Column::right("ratio", "99.99"), Column::right("max", "9.99"), Column::left("result", "FAIL".len())]);
    Table::new(&columns.collect::<Vec<_>>())
}

/// One row of a bench: a kind of path at a size, both sides as measured, their ratio and the budget of the kind.
#[derive(Debug)]
pub struct Measured {
    /// The name of the kind of path.
    pub path: &'static str,
    /// The payload in bytes.
    pub size: usize,
    /// What the generated side and its baseline measured.
    pub sides: [f64; 2],
    /// The generated side over its baseline.
    pub ratio: f64,
    /// The budget of the ratio.
    pub max: f64,
}

/// Prints the table of a timing bench, saves its results under `name`, then every failure. Fails when any row or
/// side did.
pub fn finish(
    name: &str,
    table: &Table,
    rows: Vec<Measured>,
    mut failed: Vec<String>,
    started: Instant,
) -> std::process::ExitCode {
    let mut results = Results::open(name);
    failed.extend(print_rows(table, 1, rows, Some(&mut results)));
    results.save();
    // stdout, after the table: on stderr a line lands inside it.
    println!("ran {:.1}s", started.elapsed().as_secs_f64());
    for f in &failed {
        println!("FAIL {f}");
    }
    if failed.is_empty() { std::process::ExitCode::SUCCESS } else { std::process::ExitCode::FAILURE }
}

/// Sizes of one kind that may be over their budget at once: the noise of the runner puts one or two over, a change to
/// the kind more.
const TOLERATED: usize = 2;
/// How far one size may go over its budget before it fails alone.
const MARGIN: f64 = 0.10;

/// Whether each of `rows` fails: it is over its budget, and so are more than [`TOLERATED`] sizes of its kind, or it is
/// over by more than [`MARGIN`].
fn failing(rows: &[Measured]) -> Vec<bool> {
    let over = |r: &Measured| r.ratio > r.max;
    rows.iter()
        .map(|row| {
            let kind = rows.iter().filter(|r| r.path == row.path && over(r)).count();
            over(row) && (kind > TOLERATED || row.ratio > row.max + MARGIN)
        })
        .collect()
}

/// Prints `rows` by path and then by size, each side with `decimals`.
///
/// The sizes of one kind sit together, with an empty line between kinds.
/// With `results`, the generated side stands beside the one that `main` measured, and is kept there for the next run on
/// `main`.
/// Returns each row that fails: it is over its budget, and so are more than two sizes of its kind, or it is over by more
/// than 0.10. A row over its budget that does not fail shows `over`.
pub fn print_rows(
    table: &Table,
    decimals: usize,
    mut rows: Vec<Measured>,
    mut results: Option<&mut Results>,
) -> Vec<String> {
    rows.sort_by_key(|r| (r.path, r.size));
    let fails = failing(&rows);
    let mut over = vec![];
    let mut last = None;
    for (Measured { path, size, sides: [head, base], ratio, max }, failed) in rows.into_iter().zip(fails) {
        if last.is_some_and(|l| l != path) {
            println!();
        }
        last = Some(path);
        let result = if failed {
            "FAIL"
        } else if ratio > max {
            "over"
        } else {
            "ok"
        };
        let key = format!("{path}/{size}/head");
        let main = results.as_deref_mut().map(|r| {
            r.record(&key, head);
            bench_support::results::shown(r.main(&key), decimals)
        });
        let mut cells =
            vec![path.to_owned(), table::kib(size), format!("{head:.decimals$}"), format!("{base:.decimals$}")];
        cells.extend(main);
        cells.extend([format!("{ratio:.2}"), format!("{max:.2}"), result.to_owned()]);
        table.row(&cells);
        if failed {
            over.push(format!("{path} at {}", table::size(size)));
        }
    }
    over
}

/// One kind of path, the request that it gets at one size, and its budgets against its baseline.
///
/// The allocation budget at each of [`BENCH_SIZES`] is the ratio of the kind at that size, the higher of Linux and
/// macOS, rounded up to the next 0.05: counts are the same on every run of one OS, so it needs no other margin. The
/// last one also holds at the larger sizes of `benches/memory.rs`. The time budget at each of [`BENCH_SIZES`] is the
/// worst ratio of the kind at that size in the CI runs so far and a tenth more, rounded up to the next 0.05: ratios
/// differ between machines, so they come from the runner that enforces them. Lower a budget when a change makes the
/// kind cheaper.
#[derive(Debug)]
pub struct Path {
    /// The kind of path, as the tables show it.
    pub name: &'static str,
    method: &'static str,
    uri: &'static str,
    content_type: &'static str,
    accept: &'static str,
    body: Bytes,
    /// At most how many times the allocations of the baseline, at each of [`BENCH_SIZES`].
    pub max_allocs: [f64; BENCH_SIZES.len()],
    /// At most how many times the time of the baseline in a release build, at each of [`BENCH_SIZES`]: the worst ratio
    /// on the CI runner plus 0.05, rounded up to the next 0.05. A run fails only as [`print_rows`] says.
    pub max_time: [f64; BENCH_SIZES.len()],
    /// Its body streams, so it keeps about the same heap at any size.
    pub streamed: bool,
    /// Its request fails a check, so both sides refuse it with the same problem.
    pub refused: bool,
}

/// Returns the budget of `budgets` at `size`: that of the largest of [`BENCH_SIZES`] up to it, else of the smallest.
#[must_use]
pub fn allocs_at(budgets: &[f64; BENCH_SIZES.len()], size: usize) -> f64 {
    budgets[BENCH_SIZES.iter().rposition(|&s| s <= size).unwrap_or(0)]
}

/// Every kind of path at `size`. Set [`SIZE`] to it before the routers serve.
pub fn paths(size: usize) -> Vec<Path> {
    let path = |name, method, uri, accept, (max_allocs, max_time)| Path {
        name,
        method,
        uri,
        content_type: "",
        accept,
        body: Bytes::new(),
        max_allocs,
        max_time,
        streamed: false,
        refused: false,
    };
    vec![
        Path {
            content_type: "application/octet-stream",
            body: upload_body(size),
            streamed: true,
            ..path("upload", "PUT", "/up/files/a", "*/*", ([0.85, 0.85, 0.85, 0.85], [1.6, 1.65, 1.65, 1.8]))
        },
        Path {
            content_type: SCAN_TYPE,
            body: scan_body(size),
            ..path("multipart_b64", "POST", "/mp/scans", "*/*", ([0.9, 0.9, 0.9, 0.9], [1.4, 1.4, 1.45, 1.25]))
        },
        Path {
            streamed: true,
            ..path(
                "download",
                "GET",
                "/dl/exports/x",
                "application/zip",
                ([0.9, 0.9, 0.9, 1.0], [2.05, 2.05, 1.95, 1.3]),
            )
        },
        path("query_array", "GET", SECTIONS, "*/*", ([0.89, 0.89, 0.89, 0.89], [1.9, 1.9, 1.9, 1.9])),
        path(
            "json_get",
            "GET",
            "/dl/exports/x/manifest",
            "application/json",
            ([0.85, 0.9, 1.0, 1.0], [1.6, 1.25, 1.1, 1.15]),
        ),
        Path {
            content_type: "application/json",
            body: manifest_body(),
            ..path("json_put", "PUT", "/dl/exports/x/manifest", "*/*", ([0.9, 1.0, 1.0, 1.0], [1.6, 1.35, 1.2, 1.1]))
        },
        Path {
            streamed: true,
            ..path(
                "sse",
                "GET",
                "/sse/hives/stream",
                "text/event-stream",
                ([1.0, 1.0, 1.0, 1.0], [2.0, 1.65, 1.55, 1.5]),
            )
        },
        Path {
            streamed: true,
            ..path(
                "jsonl",
                "GET",
                "/sse/hives/lines",
                "application/jsonl",
                ([0.95, 1.0, 1.0, 1.0], [2.0, 1.65, 1.6, 1.6]),
            )
        },
        Path {
            content_type: "application/xml",
            body: shipment_body(size),
            ..path("xml", "POST", "/xml/shipments", "application/xml", ([0.65, 0.4, 0.25, 0.25], [1.1, 0.95, 0.9, 0.9]))
        },
        Path {
            content_type: "application/x-www-form-urlencoded",
            body: member_body(),
            ..path("form", "POST", "/val/customers/import", "*/*", ([0.85, 0.85, 0.85, 0.85], [1.7, 1.75, 1.75, 1.75]))
        },
        Path {
            content_type: "application/json",
            body: order_body(size, false),
            ..path("json_nested", "POST", "/val/orders", "*/*", ([0.9, 1.1, 1.25, 1.25], [1.7, 1.55, 1.6, 1.6]))
        },
        Path {
            content_type: "application/json",
            body: order_body(size, true),
            refused: true,
            ..path("json_refused", "POST", "/val/orders", "*/*", ([2.3, 3.2, 3.85, 4.0], [3.2, 3.95, 4.25, 4.25]))
        },
    ]
}

/// The request with its body in frames, as a socket delivers it. One `Bytes` would cost the server nothing to receive.
fn request(path: &Path) -> Request<Body> {
    let body = path.body.clone();
    let frames: Vec<_> = (0..body.len().div_ceil(FRAME))
        .map(|i| Ok::<_, std::io::Error>(body.slice(i * FRAME..((i + 1) * FRAME).min(body.len()))))
        .collect();
    let mut request = Request::builder().method(path.method).uri(path.uri).header(header::ACCEPT, path.accept);
    if !path.content_type.is_empty() {
        request = request.header(header::CONTENT_TYPE, path.content_type);
    }
    // No body is no body: hyper gives a `GET` an empty one.
    let body = if frames.is_empty() { Body::empty() } else { Body::from_stream(futures_util::stream::iter(frames)) };
    request.body(body).unwrap_or_default()
}

/// Serves one request and collects its whole response. Its status and the frames of its body.
pub async fn serve<S: Serves>(service: &S, path: &Path) -> (u16, usize) {
    let Ok(resp) = service.clone().oneshot(request(path)).await;
    let status = resp.status().as_u16();
    let mut body = resp.into_body();
    let mut frames = 0;
    while let Some(Ok(frame)) = body.frame().await {
        std::hint::black_box(frame);
        frames += 1;
    }
    (status, frames)
}

/// What a side answers in full: its status, its `Content-Type` and its body.
async fn answer<S: Serves>(service: &S, path: &Path) -> (u16, String, Vec<u8>) {
    let Ok(resp) = service.clone().oneshot(request(path)).await;
    let status = resp.status().as_u16();
    let content_type = resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    let mut body = resp.into_body();
    let mut bytes = Vec::new();
    while let Some(Ok(frame)) = body.frame().await {
        if let Ok(data) = frame.into_data() {
            bytes.extend_from_slice(&data);
        }
    }
    (status, content_type, bytes)
}

/// Both sides succeed, or both refuse a path that is refused, with the same answer: the same status, `Content-Type`
/// and body bytes. Otherwise their costs compare different work.
pub async fn same_answer(generated: &impl Serves, baseline: &Router, path: &Path) -> Result<(), String> {
    let (ours, theirs) = (answer(generated, path).await, answer(baseline, path).await);
    let at = format!("{} at {}", path.name, table::size(size()));
    if (ours.0 >= 300) != path.refused || (theirs.0 >= 300) != path.refused {
        return Err(format!("{at}: answered {}, its baseline {}", ours.0, theirs.0));
    }
    if ours.0 != theirs.0 || ours.1 != theirs.1 {
        return Err(format!("{at}: answered {} {:?}, its baseline {} {:?}", ours.0, ours.1, theirs.0, theirs.1));
    }
    if ours.2 != theirs.2 {
        let first = ours.2.iter().zip(&theirs.2).take_while(|(a, b)| a == b).count();
        let (a, b) = (ours.2.len(), theirs.2.len());
        return Err(format!("{at}: bodies differ from byte {first} ({a} bytes, its baseline {b})"));
    }
    Ok(())
}

/// The mutexes that Honig makes for one request that a generated server answers: the slot of the request body. The
/// baselines make none.
pub const SERVER_LOCKS: u64 = 1;

/// The allocations of a `std::sync::Mutex` on its first lock.
///
/// Where std builds it on a pthread mutex (Apple targets)
/// it boxes one: 1. Where it builds it on a futex (Linux, the CI) none: 0. Honig makes a few per request.
pub fn lock_box() -> u64 {
    let lock = std::sync::Mutex::new(());
    let mark = counting::start();
    drop(std::hint::black_box(&lock).lock());
    mark.stop().0
}

/// Tries of one request whose allocations and heap count: the fewest of them. A first request also builds what is
/// kept for the next.
const TRIES: usize = 3;

/// The allocations and the peak live heap in KiB of one request: the fewest of a few.
pub async fn heap(router: &Router, path: &Path) -> (u64, isize) {
    heap_of(async || {
        serve(router, path).await;
    })
    .await
}

/// [`heap`] of any call.
pub async fn heap_of(once: impl AsyncFn()) -> (u64, isize) {
    let (mut allocs, mut peak) = (u64::MAX, isize::MAX);
    for _ in 0..TRIES {
        let mark = counting::start();
        once().await;
        let (a, p) = mark.stop();
        allocs = allocs.min(a);
        peak = peak.min(p);
    }
    (allocs, peak >> 10)
}

/// The time of one call of `once` in a round of `n`.
async fn round(once: &impl AsyncFn(), n: u32) -> Duration {
    let started = Instant::now();
    for _ in 0..n {
        once().await;
    }
    started.elapsed() / n
}

/// What [`times`] measured: each side's median time of one request and the median ratio of the two.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// The median time of one generated request.
    pub generated: Duration,
    /// The median time of one baseline request.
    pub baseline: Duration,
    /// How many times the time of its baseline the generated path needs.
    pub ratio: f64,
}

/// Pairs of rounds, one of each side in turn. The median ratio of a pair counts: a stall moves it least.
const ROUNDS: usize = 15;
/// About how long one round of the baseline lasts.
const ROUND: Duration = Duration::from_millis(4);
/// Measurements of a side before its ratio stays over its budget.
const ATTEMPTS: usize = 3;

/// [`times_of`] a generated path and its baseline.
pub async fn times(generated: &impl Serves, baseline: &Router, path: &Path, max: f64) -> Timing {
    let head = async || {
        std::hint::black_box(serve(generated, path).await);
    };
    let base = async || {
        std::hint::black_box(serve(baseline, path).await);
    };
    times_of(&head, &base, max).await
}

/// Times two calls: `head`, the generated side, and `base`, its baseline.
///
/// A shared CI runner stalls now and then, so a ratio over `max` is measured again, up to `ATTEMPTS` times in all, and
/// the lowest counts. A real slowdown fails every attempt and a stall does not.
pub async fn times_of(head: &impl AsyncFn(), base: &impl AsyncFn(), max: f64) -> Timing {
    let mut best = pairs(head, base).await;
    for _ in 1..ATTEMPTS {
        if best.ratio <= max {
            break;
        }
        let again = pairs(head, base).await;
        if again.ratio < best.ratio {
            best = again;
        }
    }
    best
}

/// Times [`ROUNDS`] pairs of rounds: one of `head`, then one of `base`. A round lasts about [`ROUND`] for the baseline.
/// The ratio is the median of the ratios of each pair: a stall of the machine slows the two rounds of a pair alike or
/// one pair only, so it barely moves the median.
async fn pairs(head: &impl AsyncFn(), base: &impl AsyncFn()) -> Timing {
    let once = round(base, 1).await.max(Duration::from_nanos(1));
    let n = u32::try_from(ROUND.as_nanos() / once.as_nanos()).unwrap_or(1).clamp(1, 5000);
    let mut pairs = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        pairs.push((round(head, n).await, round(base, n).await));
    }
    let median = |mut values: Vec<f64>| {
        values.sort_by(f64::total_cmp);
        values.get(values.len() / 2).copied().unwrap_or_default()
    };
    let seconds =
        |side: fn(&(Duration, Duration)) -> Duration| median(pairs.iter().map(|p| side(p).as_secs_f64()).collect());
    Timing {
        generated: Duration::from_secs_f64(seconds(|p| p.0)),
        baseline: Duration::from_secs_f64(seconds(|p| p.1)),
        ratio: median(pairs.iter().map(|(g, b)| g.as_secs_f64() / b.as_secs_f64().max(f64::MIN_POSITIVE)).collect()),
    }
}

/// Honig that requests are served on. One thread: the allocations that it counts are the request's.
///
/// # Panics
///
/// When tokio cannot build it.
pub fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a tokio runtime")
}

/// The generated servers and their baselines with [`SIZE`] set to `size`.
pub fn at(size: usize) -> (Router, Router) {
    SIZE.store(size, Ordering::Relaxed);
    (generated(), baseline())
}

#[cfg(test)]
mod tests {
    use super::{Measured, bench_table, print_rows};

    fn rows(ratios: [f64; 4]) -> Vec<Measured> {
        (crate::BENCH_SIZES.into_iter().zip(ratios))
            .map(|(size, ratio)| Measured { path: "json_get", size, sides: [1.0, 1.0], ratio, max: 1.5 })
            .collect()
    }

    /// The noise of the runner puts one or two sizes of a kind a little over their budget: the run passes.
    #[test]
    fn noise_at_two_sizes_passes() {
        let table = bench_table("head_µs", "base_µs", None, "99999.9");
        assert!(print_rows(&table, 1, rows([1.53, 1.55, 1.2, 1.1]), None).is_empty());
    }

    /// A change to a kind puts three sizes over, or one far over: the run fails.
    #[test]
    fn a_slower_kind_fails() {
        let table = bench_table("head_µs", "base_µs", None, "99999.9");
        assert_eq!(print_rows(&table, 1, rows([1.53, 1.55, 1.52, 1.1]), None).len(), 3);
        assert_eq!(print_rows(&table, 1, rows([1.7, 1.2, 1.2, 1.1]), None).len(), 1);
    }
}
