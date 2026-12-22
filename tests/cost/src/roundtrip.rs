//! The cost of a roundtrip: business code calls a client, the request crosses a server to its handler and the answer
//! comes back decoded into a value.
//!
//! The generated client (`head`) against a hand-rolled client over the hand-rolled baseline (`base`). The generated
//! client sends to the generated server or to the baseline: see [`Server`]. Each client sends through an axum router,
//! in the process: no socket adds noise. The values that the clients send are built once, before any call, as business code
//! keeps them.

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{Request, header};
use honig::Streamed;
use honig::TowerTransport;
use http_body_util::BodyExt;
use tower::ServiceExt;

use e2e::{v32_download, v32_multipart, v32_sse_items, v32_uploads, v32_validation, v32_xml};

/// What a client ends with, the same for both sides. Only [`same_answer`] compares it.
#[derive(Debug, PartialEq, Eq)]
pub enum Seen {
    /// A status without a body.
    Done,
    /// The bytes and chunks that an upload counted.
    Counted(i64, i64),
    /// The body of a download.
    Bytes(Vec<u8>),
    /// The entries of a manifest.
    Names(Vec<String>),
    /// The hive and jars of each event.
    Hives(Vec<(String, i64)>),
    /// The id, recipient and parcels of a shipment.
    Shipment(i64, String, Vec<(String, Option<i64>)>),
}

/// A kind of roundtrip: a kind of path of `crate::paths`.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// A file streamed up.
    Upload,
    /// A scan in a multipart form, its part in base64.
    MultipartB64,
    /// A file streamed down.
    Download,
    /// The manifest fetched as JSON.
    JsonGet,
    /// The manifest replaced as JSON.
    JsonPut,
    /// Hive events as server-sent events.
    Sse,
    /// Hive events as server-sent events whose items are a union.
    SseUnion,
    /// Hive events as JSON Lines.
    Jsonl,
    /// A shipment sent as XML and echoed.
    Xml,
    /// A customer added from a URL-encoded form.
    Form,
}

impl Kind {
    /// The name of its path in `crate::paths`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Upload => "upload",
            Self::MultipartB64 => "multipart_b64",
            Self::Download => "download",
            Self::JsonGet => "json_get",
            Self::JsonPut => "json_put",
            Self::Sse => "sse",
            Self::SseUnion => "sse_union",
            Self::Jsonl => "jsonl",
            Self::Xml => "xml",
            Self::Form => "form",
        }
    }
}

/// One kind of roundtrip and its budgets against its baseline, set as `crate::Path` sets them.
#[derive(Debug)]
pub struct Trip {
    /// The kind of roundtrip.
    pub kind: Kind,
    /// At most how many times the allocations of the baseline, at each of `crate::BENCH_SIZES`.
    pub max_allocs: [f64; crate::BENCH_SIZES.len()],
    /// At most how many times the time of the baseline in a release build, at each of `crate::BENCH_SIZES`, set as
    /// `crate::Path::max_time` is.
    pub max_time: [f64; crate::BENCH_SIZES.len()],
}

const fn trip(
    kind: Kind,
    (max_allocs, max_time): ([f64; crate::BENCH_SIZES.len()], [f64; crate::BENCH_SIZES.len()]),
) -> Trip {
    Trip { kind, max_allocs, max_time }
}

/// Every kind of roundtrip: the kinds of path of `crate::paths`.
pub const TRIPS: [Trip; 10] = [
    trip(Kind::Upload, ([1.05, 1.05, 1.05, 1.05], [1.75, 1.75, 1.75, 1.75])),
    trip(Kind::MultipartB64, ([1.65, 1.65, 1.65, 1.65], [2.1, 1.9, 1.4, 1.1])),
    trip(Kind::Download, ([1.15, 1.15, 1.15, 1.15], [1.85, 1.8, 1.55, 1.05])),
    trip(Kind::JsonGet, ([1.05, 1.0, 1.0, 1.05], [1.65, 1.25, 1.1, 1.1])),
    trip(Kind::JsonPut, ([1.05, 1.0, 1.0, 1.05], [1.45, 1.2, 1.05, 1.05])),
    trip(Kind::Sse, ([1.3, 1.1, 1.05, 1.05], [1.65, 1.6, 1.6, 1.6])),
    trip(Kind::SseUnion, ([1.4, 1.45, 1.5, 1.5], [2.3, 2.55, 2.7, 2.7])),
    trip(Kind::Jsonl, ([1.15, 1.05, 1.05, 1.05], [1.55, 1.65, 1.65, 1.7])),
    trip(Kind::Xml, ([0.6, 0.35, 0.25, 0.25], [1.15, 1.1, 1.05, 1.05])),
    trip(Kind::Form, ([1.35, 1.35, 1.35, 1.35], [1.7, 1.7, 1.7, 1.7])),
];

/// The server that the generated client sends to.
#[derive(Debug, Clone, Copy)]
pub enum Server {
    /// The generated server: a roundtrip of generated code from end to end.
    Generated,
    /// The baseline that the hand-rolled client sends to too: only the clients differ.
    Baseline,
}

/// The generated clients, each over a router under the prefix of its fixture.
pub struct Head {
    up: v32_uploads::api::Client,
    mp: v32_multipart::api::Client,
    dl: v32_download::api::Client,
    sse: v32_sse_items::api::Client,
    xml: v32_xml::api::Client,
    val: v32_validation::api::Client,
    put_file: v32_uploads::api::operations::put_file::Params,
    upload_scan: v32_multipart::api::operations::upload_scan::Params,
    create_shipment: v32_xml::api::operations::create_shipment::Params,
    add_customer: v32_validation::api::operations::add_customer::Params,
    replace_manifest: v32_download::api::operations::replace_manifest::Params,
}

impl std::fmt::Debug for Head {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Head").finish_non_exhaustive()
    }
}

/// The hand-rolled client: the baseline router and the values that it sends.
pub struct Base {
    router: Router,
    upload: Bytes,
    scan: Vec<u8>,
    shipment: crate::servers::Shipment,
    member: Member,
    manifest: Vec<String>,
}

impl std::fmt::Debug for Base {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Base").finish_non_exhaustive()
    }
}

#[derive(serde::Serialize)]
struct Member {
    name: String,
    age: i64,
    tier: &'static str,
}

#[derive(serde::Deserialize)]
struct Counted {
    bytes: i64,
    chunks: i64,
}

#[derive(serde::Deserialize)]
struct Hive {
    hive: String,
    jars: i64,
}

fn parcels(size: usize) -> impl Iterator<Item = (String, i64)> {
    (0..(size / crate::payload::PARCEL).max(1))
        .map(|i| (format!("Parcel {i}"), 1900 + i64::try_from(i % 100).unwrap_or(0)))
}

/// Both clients with [`crate::payload::SIZE`] set to `size`, the generated one sending to `server`.
///
/// # Panics
///
/// When a client or a value that it sends cannot be built.
pub fn at(size: usize, server: Server) -> (Head, Base) {
    let (generated, baseline) = crate::servers::at(size);
    let router = match server {
        Server::Generated => generated,
        Server::Baseline => baseline.clone(),
    };
    let over = || TowerTransport::new(router.clone());
    let raw = crate::payload::upload_body(size);
    let shipment = v32_xml::api::types::Shipment::new(
        1,
        "Anne".to_owned(),
        parcels(size)
            .map(|(name, grams)| v32_xml::api::types::Parcel::builder().name(name).grams(grams).build())
            .collect(),
    );
    let customer = v32_validation::api::types::Customer::builder()
        .name("Alice")
        .tier(v32_validation::api::types::CustomerTier::Gold)
        .age(30)
        .build()
        .expect("a valid customer");
    let head = Head {
        up: v32_uploads::api::Client::new("/up", over()).unwrap(),
        mp: v32_multipart::api::Client::new("/mp", over()).unwrap(),
        dl: v32_download::api::Client::new("/dl", over()).unwrap(),
        sse: v32_sse_items::api::Client::new("/sse", over()).unwrap(),
        xml: v32_xml::api::Client::new("/xml", over()).unwrap(),
        val: v32_validation::api::Client::new("/val", over()).unwrap(),
        put_file: v32_uploads::api::operations::put_file::Params::new("a".to_owned(), raw.clone()),
        upload_scan: v32_multipart::api::operations::upload_scan::Params::new(
            v32_multipart::api::types::UploadScanBody::new(raw.clone()),
        ),
        create_shipment: v32_xml::api::operations::create_shipment::Params::new(shipment)
            .media_type(v32_xml::api::operations::create_shipment::MediaType::Xml),
        replace_manifest: v32_download::api::operations::replace_manifest::Params::new(
            "x".to_owned(),
            crate::payload::manifest(),
        ),
        add_customer: v32_validation::api::operations::add_customer::Params::new(
            v32_validation::api::operations::add_customer::Body::XWwwFormUrlencoded(customer),
        ),
    };
    let base = Base {
        router: baseline,
        upload: raw.clone(),
        scan: raw.to_vec(),
        shipment: crate::servers::Shipment {
            namespace: "https://example.com/shipments".to_owned(),
            id: 1,
            recipient: "Anne".to_owned(),
            parcels: crate::servers::Parcels {
                parcel: parcels(size)
                    .map(|(name, grams)| crate::servers::Parcel { name, grams: Some(grams) })
                    .collect(),
            },
        },
        member: Member { name: "Alice".to_owned(), age: 30, tier: "gold" },
        manifest: crate::payload::manifest(),
    };
    (head, base)
}

fn shipment(id: i64, recipient: String, parcels: impl Iterator<Item = (String, Option<i64>)>) -> Seen {
    Seen::Shipment(id, recipient, parcels.collect())
}

/// One roundtrip of the generated client.
pub async fn head(c: &Head, trip: Kind) -> Result<Seen, String> {
    let failed = |e: honig::ClientError| e.to_string();
    Ok(match trip {
        Kind::Upload => match c.up.put_file(&c.put_file).await.map_err(failed)? {
            v32_uploads::api::operations::put_file::Response::Ok(ok) => Seen::Counted(ok.bytes, ok.chunks),
        },
        Kind::MultipartB64 => match c.mp.upload_scan(&c.upload_scan).await.map_err(failed)? {
            v32_multipart::api::operations::upload_scan::Response::NoContent => Seen::Done,
        },
        Kind::Download => {
            let params = v32_download::api::operations::get_export::Params::new("x");
            match c.dl.get_export(params).await.map_err(failed)? {
                v32_download::api::operations::get_export::Response::Ok(blob) => {
                    Seen::Bytes(blob.collect().await.map_err(failed)?)
                }
                v32_download::api::operations::get_export::Response::NotFound => return Err("not found".to_owned()),
            }
        }
        Kind::JsonGet => {
            let params = v32_download::api::operations::get_manifest::Params::new("x".to_owned());
            match c.dl.get_manifest(params).await.map_err(failed)? {
                v32_download::api::operations::get_manifest::Response::Ok { body, .. } => Seen::Names(body),
                v32_download::api::operations::get_manifest::Response::NotFound => return Err("not found".to_owned()),
            }
        }
        Kind::JsonPut => match c.dl.replace_manifest(&c.replace_manifest).await.map_err(failed)? {
            v32_download::api::operations::replace_manifest::Response::NoContent => Seen::Done,
            v32_download::api::operations::replace_manifest::Response::PreconditionFailed => {
                return Err("precondition failed".to_owned());
            }
        },
        Kind::Sse => match c.sse.hive_stream(crate::payload::HIVE.to_owned()).await.map_err(failed)? {
            Streamed::Stream(items) => Seen::Hives(streamed_hives(items).await?),
            Streamed::Whole(_) => return Err("a whole response".to_owned()),
        },
        Kind::SseUnion => match c.sse.hive_changes(crate::payload::HIVE.to_owned()).await.map_err(failed)? {
            Streamed::Stream(items) => Seen::Hives(changed_hives(items).await?),
            Streamed::Whole(_) => return Err("a whole response".to_owned()),
        },
        Kind::Jsonl => match c.sse.hive_lines(crate::payload::HIVE.to_owned()).await.map_err(failed)? {
            Streamed::Stream(items) => Seen::Hives(streamed_hives(items).await?),
            Streamed::Whole(_) => return Err("a whole response".to_owned()),
        },
        Kind::Xml => match c.xml.create_shipment(&c.create_shipment).await.map_err(failed)? {
            v32_xml::api::operations::create_shipment::Response::Created(b) => {
                shipment(b.id, b.recipient, b.parcels.into_iter().map(|a| (a.name, a.grams)))
            }
        },
        Kind::Form => match c.val.add_customer(&c.add_customer).await.map_err(failed)? {
            v32_validation::api::operations::add_customer::Response::Created => Seen::Done,
        },
    })
}

/// Sends `request` to the baseline router and collects its whole body. Any status but `want` fails.
async fn call(router: &Router, request: Request<Body>, want: u16) -> Result<Bytes, String> {
    let Ok(resp) = router.clone().oneshot(request).await;
    let status = resp.status().as_u16();
    let body = resp.into_body().collect().await.map_err(|e| e.to_string())?.to_bytes();
    if status == want { Ok(body) } else { Err(format!("answered {status}")) }
}

fn get(uri: &str, accept: &str) -> Request<Body> {
    Request::get(uri)
        .header(header::HOST, "localhost")
        .header(header::ACCEPT, accept)
        .body(Body::empty())
        .unwrap_or_default()
}

fn post(method: &str, uri: &str, content_type: &str, body: impl Into<Body>) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, "localhost")
        .header(header::CONTENT_TYPE, content_type)
        .body(body.into())
        .unwrap_or_default()
}

fn json<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, String> {
    sonic_rs::from_slice(body).map_err(|e| e.to_string())
}

/// Each hive of `items` as it arrives: its name and its jars.
async fn streamed_hives(
    items: honig::ItemStream<v32_sse_items::api::types::HiveEvent>,
) -> Result<Vec<(String, i64)>, String> {
    use futures_util::TryStreamExt as _;
    items.no_reconnect().map_ok(|t| (t.hive, t.jars)).try_collect().await.map_err(|e| e.to_string())
}

/// The hives of a stream of changes: each change counts jars.
async fn changed_hives(
    items: honig::ItemStream<v32_sse_items::api::types::HiveChange>,
) -> Result<Vec<(String, i64)>, String> {
    use futures_util::TryStreamExt as _;
    use v32_sse_items::api::types::HiveChange;
    let changes: Vec<HiveChange> = items.no_reconnect().try_collect().await.map_err(|e| e.to_string())?;
    (changes.into_iter())
        .map(|change| match change {
            HiveChange::Event(t) => Ok((t.hive, t.jars)),
            HiveChange::Closed(t) => Err(format!("hive {} closed", t.hive)),
        })
        .collect()
}

fn hives<'a>(records: impl Iterator<Item = &'a [u8]>) -> Result<Seen, String> {
    let mut hives = vec![];
    for record in records {
        let t: Hive = sonic_rs::from_slice(record).map_err(|e| e.to_string())?;
        hives.push((t.hive, t.jars));
    }
    Ok(Seen::Hives(hives))
}

/// One roundtrip of the hand-rolled client: serde, the codecs of the generated side and `http` requests, as a client
/// written without a generator.
pub async fn base(c: &Base, trip: Kind) -> Result<Seen, String> {
    let r = &c.router;
    Ok(match trip {
        Kind::Upload => {
            let body = call(r, post("PUT", "/up/files/a", "application/octet-stream", c.upload.clone()), 200).await?;
            let counted: Counted = json(&body)?;
            Seen::Counted(counted.bytes, counted.chunks)
        }
        Kind::MultipartB64 => {
            call(r, post("POST", "/mp/scans", crate::payload::SCAN_TYPE, crate::payload::scan_form(&c.scan)), 204)
                .await?;
            Seen::Done
        }
        Kind::Download => Seen::Bytes(call(r, get("/dl/exports/x", "application/zip"), 200).await?.to_vec()),
        Kind::JsonGet => {
            let manifest = call(r, get("/dl/exports/x/manifest", "application/json"), 200).await?;
            Seen::Names(json(&manifest)?)
        }
        Kind::JsonPut => {
            let body = sonic_rs::to_vec(&c.manifest).map_err(|e| e.to_string())?;
            call(r, post("PUT", "/dl/exports/x/manifest", "application/json", body), 204).await?;
            Seen::Done
        }
        Kind::Sse => {
            let body = call(r, get("/sse/hives/north/stream", "text/event-stream"), 200).await?;
            hives(body.split(|&b| b == b'\n').filter_map(|line| line.strip_prefix(b"data: ")))?
        }
        Kind::SseUnion => {
            let body = call(r, get("/sse/hives/north/changes", "text/event-stream"), 200).await?;
            hives(body.split(|&b| b == b'\n').filter_map(|line| line.strip_prefix(b"data: ")))?
        }
        Kind::Jsonl => {
            let body = call(r, get("/sse/hives/north/lines", "application/jsonl"), 200).await?;
            hives(body.split(|&b| b == b'\n').filter(|line| !line.is_empty()))?
        }
        Kind::Xml => {
            let xml = quick_xml::se::to_string(&c.shipment).map_err(|e| e.to_string())?;
            let sent = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>{xml}");
            let body = call(r, post("POST", "/xml/shipments", "application/xml", sent), 201).await?;
            let text = std::str::from_utf8(&body).map_err(|e| e.to_string())?;
            let b: crate::servers::Shipment = quick_xml::de::from_str(text).map_err(|e| e.to_string())?;
            shipment(b.id, b.recipient, b.parcels.parcel.into_iter().map(|a| (a.name, a.grams)))
        }
        Kind::Form => {
            let form = serde_urlencoded::to_string(&c.member).map_err(|e| e.to_string())?;
            call(r, post("POST", "/val/customers/import", "application/x-www-form-urlencoded", form), 201).await?;
            Seen::Done
        }
    })
}

/// Both clients end with the same value. Otherwise their costs compare different work.
pub async fn same_answer(h: &Head, b: &Base, trip: Kind) -> Result<(), String> {
    let at = format!(
        "{} at {}",
        trip.name(),
        bench_support::table::size(crate::payload::SIZE.load(std::sync::atomic::Ordering::Relaxed))
    );
    let (generated_side, baseline_side) = (head(h, trip).await, base(b, trip).await);
    match (generated_side, baseline_side) {
        (Ok(generated_side), Ok(baseline_side)) if generated_side == baseline_side => Ok(()),
        (Ok(_), Ok(_)) => Err(format!("{at}: the clients ended with different values")),
        (generated_side, baseline_side) => {
            Err(format!("{at}: {:?}, its baseline {:?}", generated_side.err(), baseline_side.err()))
        }
    }
}
