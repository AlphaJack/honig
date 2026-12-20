//! The generated servers and the hand-rolled baselines on the same paths.

use crate::payload::{
    HIVE, LIMIT, READY_BYTES, SIZE, chunks, gift_tags, hive, hive_update, items, manifest, return_records,
};
use crate::{BENCH_SIZES, Path, Serves, WHOLE_PEAK};
use honig::Blob;
use std::sync::atomic::Ordering;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::Multipart;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use futures_util::StreamExt;

use e2e::{v32_download, v32_multipart, v32_sse_items, v32_uploads, v32_validation, v32_xml};

/// Eight sections in one query parameter. The same at every size: it measures the parameter, not a body.
pub(crate) const SECTIONS: &str =
    "/dl/exports/x/sections?names=summary,photos,prices,stock,orders,returns,reviews,shipping";

/// The one export that the download paths serve: any other id is not found.
const EXPORT: &str = "x";

/// The hours in which the shop takes orders.
const OPENING_HOURS: std::ops::Range<i64> = 8..20;

struct Scans;

impl v32_multipart::api::Api for Scans {
    async fn upload(
        &self,
        req: v32_multipart::api::operations::upload::Request,
    ) -> Result<v32_multipart::api::operations::upload::Response, v32_multipart::api::ApiError> {
        std::hint::black_box(req.params.body);
        Ok(v32_multipart::api::operations::upload::Response::Created)
    }
    async fn put_icon(
        &self,
        req: v32_multipart::api::operations::put_icon::Request,
    ) -> Result<v32_multipart::api::operations::put_icon::Response, v32_multipart::api::ApiError> {
        std::hint::black_box(req.params.body);
        Ok(v32_multipart::api::operations::put_icon::Response::NoContent)
    }
    async fn upload_scan(
        &self,
        req: v32_multipart::api::operations::upload_scan::Request,
    ) -> Result<v32_multipart::api::operations::upload_scan::Response, v32_multipart::api::ApiError> {
        std::hint::black_box(req.params.body.scan.bytes.len());
        Ok(v32_multipart::api::operations::upload_scan::Response::NoContent)
    }
    async fn add_batch(
        &self,
        req: v32_multipart::api::operations::add_batch::Request,
    ) -> Result<v32_multipart::api::operations::add_batch::Response, v32_multipart::api::ApiError> {
        std::hint::black_box(req.params.body);
        Ok(v32_multipart::api::operations::add_batch::Response::NoContent)
    }
    async fn deploy(
        &self,
        req: v32_multipart::api::operations::deploy::Request,
    ) -> Result<v32_multipart::api::operations::deploy::Response, v32_multipart::api::ApiError> {
        std::hint::black_box(req.params.body);
        Ok(v32_multipart::api::operations::deploy::Response::NoContent)
    }
    async fn place_order(
        &self,
        req: v32_multipart::api::operations::place_order::Request,
    ) -> Result<v32_multipart::api::operations::place_order::Response, v32_multipart::api::ApiError> {
        std::hint::black_box(req.params.body.skus.len() + req.params.body.quantities.len());
        Ok(v32_multipart::api::operations::place_order::Response::NoContent)
    }
    async fn request_quote(
        &self,
        req: v32_multipart::api::operations::request_quote::Request,
    ) -> Result<v32_multipart::api::operations::request_quote::Response, v32_multipart::api::ApiError> {
        std::hint::black_box(req.params.body.lines.len());
        Ok(v32_multipart::api::operations::request_quote::Response::NoContent)
    }
}

struct Files;

impl v32_uploads::api::Api for Files {
    async fn put_file(
        &self,
        req: v32_uploads::api::operations::put_file::Request,
    ) -> Result<v32_uploads::api::operations::put_file::Response, v32_uploads::api::ApiError> {
        let mut body = req.params.body;
        let (mut bytes, mut chunks) = (0, 0);
        while let Some(chunk) = body.next().await {
            bytes += chunk?.len();
            chunks += 1;
        }
        let bytes = i64::try_from(bytes).unwrap_or_default();
        Ok(v32_uploads::api::operations::put_file::Response::Ok(
            v32_uploads::api::types::PutFileOk::builder().bytes(bytes).chunks(chunks).build(),
        ))
    }
}

struct Exports;

impl v32_download::api::Api for Exports {
    async fn get_export(
        &self,
        req: v32_download::api::operations::get_export::Request,
    ) -> Result<v32_download::api::operations::get_export::Response, v32_download::api::ApiError> {
        if req.params.id != EXPORT {
            return Ok(v32_download::api::operations::get_export::Response::NotFound);
        }
        let blob = Blob::stream(futures_util::stream::iter(chunks()));
        Ok(v32_download::api::operations::get_export::Response::Ok(blob))
    }
    async fn get_manifest(
        &self,
        req: v32_download::api::operations::get_manifest::Request,
    ) -> Result<v32_download::api::operations::get_manifest::Response, v32_download::api::ApiError> {
        if req.params.id != EXPORT {
            return Ok(v32_download::api::operations::get_manifest::Response::NotFound);
        }
        Ok(v32_download::api::operations::get_manifest::Response::Ok {
            body: manifest(),
            etag: None,
            last_modified: None,
        })
    }
    async fn replace_manifest(
        &self,
        req: v32_download::api::operations::replace_manifest::Request,
    ) -> Result<v32_download::api::operations::replace_manifest::Response, v32_download::api::ApiError> {
        std::hint::black_box(req.params.body.len());
        Ok(v32_download::api::operations::replace_manifest::Response::NoContent)
    }
    async fn count_sections(
        &self,
        req: v32_download::api::operations::count_sections::Request,
    ) -> Result<v32_download::api::operations::count_sections::Response, v32_download::api::ApiError> {
        std::hint::black_box(req.params.names.len());
        Ok(v32_download::api::operations::count_sections::Response::NoContent)
    }
    async fn get_thumbnail(
        &self,
        req: v32_download::api::operations::get_thumbnail::Request,
    ) -> Result<v32_download::api::operations::get_thumbnail::Response, v32_download::api::ApiError> {
        if req.params.id != EXPORT {
            return Err(v32_download::api::ApiError::from(v32_download::api::Problem::new(
                StatusCode::NOT_FOUND,
                "no such export",
            )));
        }
        let preview = Blob::stream(futures_util::stream::iter(chunks().take(1))).with_media_type("image/png");
        Ok(v32_download::api::operations::get_thumbnail::Response::Ok(preview))
    }
}

struct Hives;

impl v32_sse_items::api::Api for Hives {
    async fn hive_stream(
        &self,
        req: v32_sse_items::api::operations::hive_stream::Request,
    ) -> Result<v32_sse_items::api::operations::hive_stream::Response, v32_sse_items::api::ApiError> {
        let name = req.params.hive;
        let items =
            v32_sse_items::api::Items::stream(futures_util::stream::iter((0..items()).map(move |i| hive(&name, i))));
        Ok(v32_sse_items::api::operations::hive_stream::Response::Ok(items))
    }
    async fn hive_changes(
        &self,
        req: v32_sse_items::api::operations::hive_changes::Request,
    ) -> Result<v32_sse_items::api::operations::hive_changes::Response, v32_sse_items::api::ApiError> {
        let name = req.params.hive;
        let changes = (0..items()).map(move |i| hive(&name, i).into());
        let items = v32_sse_items::api::Items::stream(futures_util::stream::iter(changes));
        Ok(v32_sse_items::api::operations::hive_changes::Response::Ok(items))
    }
    async fn hive_lines(
        &self,
        req: v32_sse_items::api::operations::hive_lines::Request,
    ) -> Result<v32_sse_items::api::operations::hive_lines::Response, v32_sse_items::api::ApiError> {
        let name = req.params.hive;
        let items =
            v32_sse_items::api::Items::stream(futures_util::stream::iter((0..items()).map(move |i| hive(&name, i))));
        Ok(v32_sse_items::api::operations::hive_lines::Response::Ok(items))
    }
    async fn hive_updates(
        &self,
        req: v32_sse_items::api::operations::hive_updates::Request,
    ) -> Result<v32_sse_items::api::operations::hive_updates::Response, v32_sse_items::api::ApiError> {
        let hive = req.params.hive;
        let updates = (0..items()).map(move |i| hive_update(&hive, i));
        let items = v32_sse_items::api::Items::stream(futures_util::stream::iter(updates));
        Ok(v32_sse_items::api::operations::hive_updates::Response::Ok(items))
    }
    async fn support_stream(
        &self,
        req: v32_sse_items::api::operations::support_stream::Request,
    ) -> Result<v32_sse_items::api::operations::support_stream::Response, v32_sse_items::api::ApiError> {
        let event = [("ticket".to_owned(), serde_json::Value::from(req.params.ticket))].into();
        Ok(v32_sse_items::api::operations::support_stream::Response::Ok(v32_sse_items::api::Items::from(vec![event])))
    }
    async fn hive_batch(
        &self,
        mut req: v32_sse_items::api::operations::hive_batch::Request,
    ) -> Result<v32_sse_items::api::operations::hive_batch::Response, v32_sse_items::api::ApiError> {
        while let Some(hive) = req.params.body.next().await {
            std::hint::black_box(hive?);
        }
        Ok(v32_sse_items::api::operations::hive_batch::Response::NoContent)
    }
    async fn hive_top(
        &self,
        req: v32_sse_items::api::operations::hive_top::Request,
    ) -> Result<v32_sse_items::api::operations::hive_top::Response, v32_sse_items::api::ApiError> {
        let top = (0..usize::try_from(req.params.limit.get()).unwrap_or_default()).map(|i| hive(HIVE, i));
        Ok(v32_sse_items::api::operations::hive_top::Response::Ok(v32_sse_items::api::Items::from(
            top.collect::<Vec<_>>(),
        )))
    }
}

struct Shipments;

impl v32_xml::api::Api for Shipments {
    fn error_response(rejection: v32_xml::api::RejectedRequest) -> v32_xml::api::Response {
        rejection.json(&v32_xml::api::types::Problem::new(rejection.message()))
    }

    async fn create_shipment(
        &self,
        req: v32_xml::api::operations::create_shipment::Request,
    ) -> Result<v32_xml::api::operations::create_shipment::Response, v32_xml::api::ApiError> {
        Ok(v32_xml::api::operations::create_shipment::Response::Created(req.params.body))
    }

    async fn list_parcels(
        &self,
        req: v32_xml::api::operations::list_parcels::Request,
    ) -> Result<v32_xml::api::operations::list_parcels::Response, v32_xml::api::ApiError> {
        let count = req.params.limit.map_or(1, |limit| usize::try_from(limit.get()).unwrap_or_default());
        let parcels = (0..count).map(|i| v32_xml::api::types::Parcel::builder().name(format!("Parcel {i}")).build());
        Ok(v32_xml::api::operations::list_parcels::Response::Ok(parcels.collect()))
    }

    async fn label_parcels(
        &self,
        req: v32_xml::api::operations::label_parcels::Request,
    ) -> Result<v32_xml::api::operations::label_parcels::Response, v32_xml::api::ApiError> {
        Ok(v32_xml::api::operations::label_parcels::Response::Ok(
            i64::try_from(req.params.body.len()).unwrap_or_default(),
        ))
    }

    async fn get_shipment(
        &self,
        req: v32_xml::api::operations::get_shipment::Request,
    ) -> Result<v32_xml::api::operations::get_shipment::Response, v32_xml::api::ApiError> {
        let problem = v32_xml::api::types::Problem::new(format!("no shipment {}", req.params.id));
        Ok(v32_xml::api::operations::get_shipment::Response::NotFound(problem))
    }
}

struct Members;

impl v32_validation::api::Api for Members {
    fn error_response(rejection: v32_validation::api::RejectedRequest) -> v32_validation::api::Response {
        rejection.response()
    }

    async fn create_customer(
        &self,
        req: v32_validation::api::operations::create_customer::Request,
    ) -> Result<v32_validation::api::operations::create_customer::Response, v32_validation::api::ApiError> {
        Ok(v32_validation::api::operations::create_customer::Response::Created(Box::new(req.params.body)))
    }
    async fn get_mode(
        &self,
        req: v32_validation::api::operations::get_mode::Request,
    ) -> Result<v32_validation::api::operations::get_mode::Response, v32_validation::api::ApiError> {
        let mode = if OPENING_HOURS.contains(&req.params.hour.get()) {
            v32_validation::api::types::GetModeOk::On
        } else {
            v32_validation::api::types::GetModeOk::Off
        };
        Ok(v32_validation::api::operations::get_mode::Response::Ok(mode))
    }
    async fn create_shipment(
        &self,
        req: v32_validation::api::operations::create_shipment::Request,
    ) -> Result<v32_validation::api::operations::create_shipment::Response, v32_validation::api::ApiError> {
        std::hint::black_box(req.params.body);
        Ok(v32_validation::api::operations::create_shipment::Response::Created)
    }
    async fn login(
        &self,
        req: v32_validation::api::operations::login::Request,
    ) -> Result<v32_validation::api::operations::login::Response, v32_validation::api::ApiError> {
        let login = v32_validation::api::types::Login::builder().user(req.params.body.user).token("t0k").build();
        Ok(v32_validation::api::operations::login::Response::Created(login))
    }
    async fn add_customer(
        &self,
        req: v32_validation::api::operations::add_customer::Request,
    ) -> Result<v32_validation::api::operations::add_customer::Response, v32_validation::api::ApiError> {
        std::hint::black_box(req.params.body);
        Ok(v32_validation::api::operations::add_customer::Response::Created)
    }
    async fn add_address(
        &self,
        req: v32_validation::api::operations::add_address::Request,
    ) -> Result<v32_validation::api::operations::add_address::Response, v32_validation::api::ApiError> {
        std::hint::black_box(req.params.body);
        Ok(v32_validation::api::operations::add_address::Response::Created)
    }
    async fn add_badge(
        &self,
        req: v32_validation::api::operations::add_badge::Request,
    ) -> Result<v32_validation::api::operations::add_badge::Response, v32_validation::api::ApiError> {
        std::hint::black_box(req.params.body);
        Ok(v32_validation::api::operations::add_badge::Response::Created)
    }
    async fn add_closed(
        &self,
        req: v32_validation::api::operations::add_closed::Request,
    ) -> Result<v32_validation::api::operations::add_closed::Response, v32_validation::api::ApiError> {
        std::hint::black_box(req.params.body);
        Ok(v32_validation::api::operations::add_closed::Response::Created)
    }
    async fn place_order(
        &self,
        req: v32_validation::api::operations::place_order::Request,
    ) -> Result<v32_validation::api::operations::place_order::Response, v32_validation::api::ApiError> {
        std::hint::black_box(req.params.body.lines.len());
        Ok(v32_validation::api::operations::place_order::Response::Created)
    }

    async fn submit_document(
        &self,
        req: v32_validation::api::operations::submit_document::Request,
    ) -> Result<v32_validation::api::operations::submit_document::Response, v32_validation::api::ApiError> {
        std::hint::black_box(&req.params.body);
        Ok(v32_validation::api::operations::submit_document::Response::Created)
    }

    async fn submit_return(
        &self,
        req: v32_validation::api::operations::submit_return::Request,
    ) -> Result<v32_validation::api::operations::submit_return::Response, v32_validation::api::ApiError> {
        std::hint::black_box(&req.params.body);
        Ok(v32_validation::api::operations::submit_return::Response::Created)
    }

    async fn submit_claim(
        &self,
        req: v32_validation::api::operations::submit_claim::Request,
    ) -> Result<v32_validation::api::operations::submit_claim::Response, v32_validation::api::ApiError> {
        std::hint::black_box(&req.params.body);
        Ok(v32_validation::api::operations::submit_claim::Response::Created)
    }

    async fn get_return(
        &self,
        req: v32_validation::api::operations::get_return::Request,
    ) -> Result<v32_validation::api::operations::get_return::Response, v32_validation::api::ApiError> {
        let records = return_records().map(|(uid, title, price)| {
            v32_validation::api::types::ReturnRecord::builder()
                .uid(uid)
                .title(title)
                .price(price)
                .tags(gift_tags())
                .build()
        });
        let refunded = v32_validation::api::types::Refunded::new(req.params.id, records.collect());
        Ok(v32_validation::api::operations::get_return::Response::Ok(refunded.into()))
    }
}

/// The generated servers, each under the prefix of its fixture.
pub fn generated() -> Router {
    let mp_service = v32_multipart::api::Server::new(Scans).max_body_bytes(LIMIT).into_service();
    let up_service = v32_uploads::api::Server::new(Files).max_body_bytes(LIMIT).into_service();
    let dl_service = v32_download::api::Server::new(Exports).max_body_bytes(LIMIT).into_service();
    let sse_service = v32_sse_items::api::Server::new(Hives).max_body_bytes(LIMIT).into_service();
    let xml_service = v32_xml::api::Server::new(Shipments).max_body_bytes(LIMIT).into_service();
    let val_service = v32_validation::api::Server::new(Members).max_body_bytes(LIMIT).into_service();
    Router::new()
        .nest_service("/mp", mp_service)
        .nest_service("/up", up_service)
        .nest_service("/dl", dl_service)
        .nest_service("/sse", sse_service)
        .nest_service("/xml", xml_service)
        .nest_service("/val", val_service)
}

/// The lines of a `multipart/mixed` batch: each part after its headers is one line as JSON.
async fn baseline_batch(body: Bytes) -> StatusCode {
    let Some(parts) = body.strip_prefix(b"--batch\r\n") else { return StatusCode::BAD_REQUEST };
    let mut lines = vec![];
    for part in std::str::from_utf8(parts).unwrap_or_default().split("\r\n--batch") {
        let Some((_, json)) = part.split_once("\r\n\r\n") else { continue };
        match sonic_rs::from_str::<BatchLine>(json) {
            Ok(line) => lines.push((line.sku, line.quantity)),
            Err(_) => return StatusCode::BAD_REQUEST,
        }
    }
    std::hint::black_box(lines);
    StatusCode::NO_CONTENT
}

/// A line of a batch.
#[derive(serde::Deserialize)]
struct BatchLine {
    sku: String,
    quantity: i64,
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

/// What the order form schema asks: a `buyer`, a boolean `gift` if sent, and `skus` and `quantities` each one part per
/// line, each quantity an integer from 1.
async fn baseline_order_form(mut form: Multipart) -> StatusCode {
    let (mut buyer, mut gift, mut skus, mut quantities) = (None, None, vec![], vec![]);
    while let Ok(Some(field)) = form.next_field().await {
        let name = field.name().unwrap_or_default().to_owned();
        let Ok(text) = field.text().await else { return StatusCode::BAD_REQUEST };
        match name.as_str() {
            "buyer" => buyer = Some(text),
            "gift" => match text.parse::<bool>() {
                Ok(g) => gift = Some(g),
                Err(_) => return StatusCode::BAD_REQUEST,
            },
            "skus" => skus.push(text),
            "quantities" => match text.parse::<i64>() {
                Ok(q) if q >= 1 => quantities.push(q),
                _ => return StatusCode::BAD_REQUEST,
            },
            _ => {}
        }
    }
    if buyer.is_none() || skus.is_empty() || quantities.is_empty() {
        return StatusCode::BAD_REQUEST;
    }
    std::hint::black_box((buyer, gift, skus.len() + quantities.len()));
    StatusCode::NO_CONTENT
}

/// A line of a quote, checked as the generated side checks it.
#[derive(serde::Deserialize)]
struct QuoteLine {
    #[expect(dead_code, reason = "decoded for its cost")]
    sku: String,
    quantity: i64,
}

/// Reads the `buyer` part and decodes the `lines` part once with sonic-rs.
async fn baseline_quote_form(mut form: Multipart) -> StatusCode {
    let (mut buyer, mut lines) = (None, None);
    while let Ok(Some(field)) = form.next_field().await {
        let name = field.name().unwrap_or_default().to_owned();
        let Ok(bytes) = field.bytes().await else { return StatusCode::BAD_REQUEST };
        match name.as_str() {
            "buyer" => buyer = String::from_utf8(bytes.to_vec()).ok(),
            "lines" => match sonic_rs::from_slice::<Vec<QuoteLine>>(&bytes) {
                Ok(l) if l.iter().all(|l| l.quantity >= 1) => lines = Some(l),
                _ => return StatusCode::BAD_REQUEST,
            },
            _ => {}
        }
    }
    let (Some(buyer), Some(lines)) = (buyer, lines) else { return StatusCode::BAD_REQUEST };
    std::hint::black_box((buyer, lines.len()));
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

async fn baseline_export(axum::extract::Path(id): axum::extract::Path<String>) -> Response {
    if id != EXPORT {
        return StatusCode::NOT_FOUND.into_response();
    }
    let body = Body::from_stream(futures_util::stream::iter(chunks().map(Ok::<_, std::io::Error>)));
    ([(header::CONTENT_TYPE, "application/zip")], body).into_response()
}

async fn baseline_manifest(axum::extract::Path(id): axum::extract::Path<String>) -> Response {
    if id != EXPORT {
        return StatusCode::NOT_FOUND.into_response();
    }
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

/// A feed of the items as `content_type`: the items already produced go out as one chunk, each written by `write`.
fn feed(
    content_type: &'static str,
    write: impl Fn(&mut Vec<u8>, usize) -> Result<(), sonic_rs::Error> + Send + 'static,
) -> Response {
    let mut hives = futures_util::stream::iter(0..items());
    let chunks = futures_util::stream::poll_fn(move |cx| {
        let mut chunk = Vec::new();
        while chunk.len() < READY_BYTES {
            match hives.poll_next_unpin(cx) {
                std::task::Poll::Ready(Some(i)) => {
                    if let Err(e) = write(&mut chunk, i) {
                        return std::task::Poll::Ready(Some(Err(e)));
                    }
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

/// Writes `before`, the update `i` of hive `name` as JSON and `after`.
fn hive_between(
    name: String,
    before: &'static [u8],
    after: &'static [u8],
) -> impl Fn(&mut Vec<u8>, usize) -> Result<(), sonic_rs::Error> {
    move |chunk, i| {
        chunk.extend_from_slice(before);
        sonic_rs::to_writer(&mut *chunk, &hive(&name, i))?;
        chunk.extend_from_slice(after);
        Ok(())
    }
}

async fn baseline_events(axum::extract::Path(name): axum::extract::Path<String>) -> Response {
    feed("text/event-stream", hive_between(name, b"data: ", b"\n\n"))
}

async fn baseline_lines(axum::extract::Path(name): axum::extract::Path<String>) -> Response {
    feed("application/jsonl", hive_between(name, b"", b"\n"))
}

/// Writes each update of the hive field by field: its `id`, then its `data` as JSON.
async fn baseline_updates(axum::extract::Path(hive): axum::extract::Path<String>) -> Response {
    feed("text/event-stream", move |chunk, i| {
        let update = hive_update(&hive, i);
        if let Some(id) = &update.id {
            chunk.extend_from_slice(b"id: ");
            chunk.extend_from_slice(id.as_bytes());
            chunk.push(b'\n');
        }
        if let Some(data) = &update.data {
            chunk.extend_from_slice(b"data: ");
            sonic_rs::to_writer(&mut *chunk, data)?;
            chunk.push(b'\n');
        }
        chunk.push(b'\n');
        Ok(())
    })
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

/// The fields of the address form as their schema and encoding ask: `name`, `tags` as one comma-separated field,
/// `notes` as one field per note and `address` as `address[street]` and `address[postcode]`.
async fn baseline_address(axum::Form(pairs): axum::Form<Vec<(String, String)>>) -> StatusCode {
    let (mut name, mut tags, mut notes, mut street, mut postcode) = (None, None, vec![], None, None);
    for (k, v) in pairs {
        match k.as_str() {
            "name" => name = Some(v),
            "tags" => tags = Some(v.split(',').map(str::to_owned).collect::<Vec<_>>()),
            "notes" => notes.push(v),
            "address[street]" => street = Some(v),
            "address[postcode]" => postcode = Some(v),
            _ => {}
        }
    }
    let (Some(name), Some(street), Some(postcode)) = (name, street, postcode) else { return StatusCode::BAD_REQUEST };
    std::hint::black_box((name, tags, notes, street, postcode));
    StatusCode::CREATED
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

/// Decodes the object or array once with sonic-rs, as a careful hand-written server does.
async fn baseline_document(headers: axum::http::HeaderMap, body: Bytes) -> StatusCode {
    match json_body::<serde_json::Value>(&headers, &body) {
        Some(document @ (serde_json::Value::Object(_) | serde_json::Value::Array(_))) => {
            std::hint::black_box(&document);
            StatusCode::CREATED
        }
        _ => StatusCode::BAD_REQUEST,
    }
}

/// A refund or an exchange as a hand-written server types it: one struct, with exactly one of the two numbers.
#[derive(serde::Deserialize)]
struct ReturnBody {
    refund: Option<i64>,
    exchange: Option<i64>,
    records: Vec<ReturnRecord>,
}

/// A record of a refund or an exchange.
#[derive(serde::Deserialize, serde::Serialize)]
struct ReturnRecord {
    uid: Option<i64>,
    title: Option<String>,
    price: Option<f64>,
    tags: Option<Vec<String>>,
}

/// Decodes the refund or exchange once with sonic-rs, as a careful hand-written server does.
async fn baseline_return(headers: axum::http::HeaderMap, body: Bytes) -> StatusCode {
    match json_body::<ReturnBody>(&headers, &body) {
        Some(r) if r.refund.is_some() != r.exchange.is_some() => {
            for record in &r.records {
                std::hint::black_box((record.uid, &record.title, record.price, &record.tags));
            }
            StatusCode::CREATED
        }
        _ => StatusCode::BAD_REQUEST,
    }
}

/// A refund or an exchange claim as a hand-written server types it: one struct, its `kind` checked after.
#[derive(serde::Deserialize)]
struct ClaimBody {
    kind: String,
    size: Option<String>,
    records: Vec<ReturnRecord>,
}

/// Decodes the claim once with sonic-rs, as a careful hand-written server does.
async fn baseline_claim(headers: axum::http::HeaderMap, body: Bytes) -> StatusCode {
    match json_body::<ClaimBody>(&headers, &body) {
        Some(c) if c.kind == "refund" || (c.kind == "exchange" && c.size.is_some()) => {
            std::hint::black_box(&c.records);
            StatusCode::CREATED
        }
        _ => StatusCode::BAD_REQUEST,
    }
}

/// The refund that the generated side answers, written by serde with its tag last.
#[derive(serde::Serialize)]
struct Refunded {
    refund: i64,
    records: Vec<ReturnRecord>,
    kind: &'static str,
}

async fn baseline_get_return(axum::extract::Path(refund): axum::extract::Path<i64>) -> Response {
    let records = return_records().map(|(uid, title, price)| ReturnRecord {
        uid: Some(uid),
        title: Some(title),
        price: Some(price),
        tags: Some(gift_tags()),
    });
    let refunded = Refunded { refund, records: records.collect(), kind: "Refunded" };
    let Ok(body) = sonic_rs::to_vec(&refunded) else { return StatusCode::INTERNAL_SERVER_ERROR.into_response() };
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

/// The hand-rolled baselines on the same paths, nested under the same prefixes: nesting costs axum a few allocations.
pub fn baseline() -> Router {
    Router::new()
        .nest(
            "/mp",
            Router::new()
                .route("/scans", post(baseline_scan))
                .route("/batches", post(baseline_batch))
                .route("/orders", post(baseline_order_form))
                .route("/quotes", post(baseline_quote_form)),
        )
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
            Router::new()
                .route("/hives/{hive}/stream", get(baseline_events))
                .route("/hives/{hive}/changes", get(baseline_events))
                .route("/hives/{hive}/lines", get(baseline_lines))
                .route("/hives/{hive}/updates", get(baseline_updates)),
        )
        .nest("/xml", Router::new().route("/shipments", post(baseline_book)))
        .nest(
            "/val",
            Router::new()
                .route("/customers/import", post(baseline_member))
                .route("/customers/addresses", post(baseline_address))
                .route("/orders", post(baseline_order))
                .route("/documents", post(baseline_document))
                .route("/returns", post(baseline_return))
                .route("/claims", post(baseline_claim))
                .route("/returns/{id}", get(baseline_get_return)),
        )
        .layer(axum::extract::DefaultBodyLimit::max(LIMIT))
}

/// The generated server of `json_get` alone, its baseline and its path. No axum router is in front of the generated
/// server: against `json_get`, it shows how much of the time the router takes.
pub fn bare(size: usize) -> (impl Serves, Router, Path) {
    SIZE.store(size, Ordering::Relaxed);
    let generated = v32_download::api::Server::new(Exports).max_body_bytes(LIMIT).into_service();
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
        max_peak: WHOLE_PEAK,
        streamed: false,
        refused: false,
    };
    (generated, baseline, path)
}

/// The generated servers and their baselines with [`SIZE`] set to `size`.
pub fn at(size: usize) -> (Router, Router) {
    SIZE.store(size, Ordering::Relaxed);
    (generated(), baseline())
}
