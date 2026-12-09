//! A binary response streams chunk by chunk when the handler returns
//! a streamed `api::Blob`. So a large download never sits in memory whole. A manifest carries an `ETag`. The
//! server answers a `GET` that the client already has with `304`. It refuses a stale replace with `412`. A ranged
//! `GET` of an export whose length is known gets only those bytes with `206`. So a broken download resumes. An export
//! from `Blob::ranged` is opened at the range.

use assert_matches::assert_matches;
use e2e::v32_download::api::Problem;
use honig::__private::new_request;
use honig::Body;
use honig::CacheValidators;
use honig::ReqwestTransport;
use honig::http::HeaderName;
use honig::http::HeaderValue;
use std::future::Future;
use std::sync::Mutex;

use e2e::v32_download::api::{self, operations as ops};
use honig::http::StatusCode;

const CHUNKS: [&[u8]; 3] = [b"PK\x03\x04", b"\x00\xff", b"end"];

/// The first bytes of a PNG file.
const PNG: &[u8] = b"\x89PNG\r\n";

/// The export `archive`: a file whose length is known.
const ARCHIVE: &[u8] = b"PK\x03\x04 orders.csv customers.csv";

/// The export server. The manifest of export `small` changes version with each replace.
#[derive(Default)]
struct Server {
    manifest: Mutex<(u32, Vec<String>)>,
}

/// When every manifest was last modified.
const LAST_MODIFIED: &str = "Sun, 06 Nov 2026 08:49:37 GMT";

impl api::Api for Server {
    fn get_export(
        &self,
        req: ops::get_export::HandlerRequest,
    ) -> impl Future<Output = Result<ops::get_export::Response, api::ApiError>> + Send {
        let r = match req.params.id.as_str() {
            "big" => {
                ops::get_export::Response::Ok(api::Blob::stream(futures_util::stream::iter(CHUNKS.map(<[u8]>::to_vec))))
            }
            "small" => ops::get_export::Response::Ok(b"zip".to_vec().into()),
            // An export whose second chunk cannot be read: the body breaks off.
            "broken" => ops::get_export::Response::Ok(api::Blob::try_stream(futures_util::stream::iter([
                Ok(CHUNKS[0].to_vec()),
                Err("the archive cannot be read"),
            ]))),
            // A file opened where the range starts. The bytes before it are never loaded.
            "archive" => ops::get_export::Response::Ok(api::Blob::ranged(ARCHIVE.len() as u64, |first, last| {
                let (first, last) = (usize::try_from(first).unwrap_or(0), usize::try_from(last).unwrap_or(0));
                futures_util::stream::iter(ARCHIVE.get(first..=last).map(<[u8]>::to_vec))
            })),
            _ => ops::get_export::Response::NotFound,
        };
        std::future::ready(Ok(r))
    }

    fn count_sections(
        &self,
        req: ops::count_sections::HandlerRequest,
    ) -> impl Future<Output = Result<ops::count_sections::Response, api::ApiError>> + Send {
        let listed = req.params.names == ["summary", "photos"];
        std::future::ready(if listed {
            Ok(ops::count_sections::Response::NoContent)
        } else {
            Err(api::ApiError::from(Problem::new(StatusCode::BAD_REQUEST, "other sections")))
        })
    }

    fn get_thumbnail(
        &self,
        req: ops::get_thumbnail::HandlerRequest,
    ) -> impl Future<Output = Result<ops::get_thumbnail::Response, api::ApiError>> + Send {
        // `image/*` declares a range: the blob says which image it is.
        let preview = api::Blob::from(PNG.to_vec());
        let preview = match req.params.id.as_str() {
            "png" => preview.with_media("image/png"),
            "zip" => preview.with_media("application/zip"),
            _ => preview,
        };
        std::future::ready(Ok(ops::get_thumbnail::Response::Ok(preview)))
    }

    fn get_manifest(
        &self,
        req: ops::get_manifest::HandlerRequest,
    ) -> impl Future<Output = Result<ops::get_manifest::Response, api::ApiError>> + Send {
        let found = (req.params.id == "small").then(|| self.manifest.lock().map(|m| m.clone()));
        std::future::ready(match found {
            Some(Ok((version, files))) => Ok(ops::get_manifest::Response::Ok {
                body: files,
                etag: Some(format!("\"v{version}\"")),
                last_modified: Some(LAST_MODIFIED.to_owned()),
            }),
            Some(Err(_)) => {
                Err(api::ApiError::from(Problem::new(StatusCode::INTERNAL_SERVER_ERROR, "manifest lock poisoned")))
            }
            None => Ok(ops::get_manifest::Response::NotFound),
        })
    }

    async fn replace_manifest(
        &self,
        req: ops::replace_manifest::HandlerRequest,
    ) -> Result<ops::replace_manifest::Response, api::ApiError> {
        let mut manifest = self.manifest.lock().map_err(|_poisoned| {
            api::ApiError::from(Problem::new(StatusCode::INTERNAL_SERVER_ERROR, "manifest lock poisoned"))
        })?;
        let etag = format!("\"v{}\"", manifest.0);
        // 412 unless the client changed the version it received.
        req.context.preconditions(Some(CacheValidators::etag(&etag).with_last_modified(LAST_MODIFIED)))?;
        *manifest = (manifest.0 + 1, req.params.body);
        Ok(ops::replace_manifest::Response::NoContent)
    }
}

/// A response the in-process server is still producing.
type Pending = std::pin::Pin<Box<dyn Future<Output = api::Response> + Send>>;

/// The server in process. Each request that it handles sees the same manifest.
fn server() -> impl Fn(api::Request) -> Pending + Send + Sync {
    let service = api::Server::new(Server::default()).into_service();
    move |req| service.handle(req)
}

fn client() -> api::Client {
    let service = api::Server::new(Server::default()).into_service();
    api::Client::new("", service).unwrap()
}

#[tokio::test]
async fn the_server_streams_a_blob_without_buffering_it() {
    let req = new_request("GET", "/exports/big".to_owned(), vec![]).unwrap();
    let r = api::Server::new(Server::default()).into_service().handle(req).await;
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(r.headers().get("content-type").and_then(|v| v.to_str().ok()), Some("application/zip"));
    assert!(r.body().bytes().is_empty() && r.body().is_streamed(), "the chunks are still to come");
    assert_eq!(r.into_body().collect().await.unwrap(), CHUNKS.concat());
}

/// A body whose stream fails partway reaches the client as an error, whole or as chunks: never as a short body.
#[tokio::test]
async fn a_body_that_fails_partway_is_an_error_and_not_a_short_body() {
    let c = client();
    let broken = || ops::get_export::Params { id: "broken".to_owned() };
    assert!(c.get_export(broken()).await.is_err(), "the whole body");
    let ops::get_export::Response::Ok(mut chunks) = c.get_export_stream(broken()).await.unwrap() else {
        panic!("200 streams")
    };
    assert_eq!(futures_util::StreamExt::next(&mut chunks).await.unwrap().unwrap(), CHUNKS[0]);
    assert!(futures_util::StreamExt::next(&mut chunks).await.unwrap().is_err(), "the second chunk");
}

/// Over HTTP the response breaks off too: the client gets an error and not the first chunk as the whole body.
#[tokio::test]
async fn a_body_that_fails_partway_breaks_the_connection() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let service = api::Server::new(Server::default()).into_service();
    let router = axum::Router::new().fallback_service(service);
    tokio::spawn(async move { axum::serve(listener, router).await });
    let c = api::Client::new(base_url, ReqwestTransport::new()).unwrap();
    let broken = c.get_export(ops::get_export::Params { id: "broken".to_owned() }).await;
    assert!(broken.is_err(), "{broken:?}");
}

#[tokio::test]
async fn the_client_reads_a_blob_whole_or_as_chunks() {
    let c = client();
    let whole = c.get_export(ops::get_export::Params { id: "big".to_owned() }).await.unwrap();
    assert_eq!(whole, ops::get_export::Response::Ok(api::Blob::from(CHUNKS.concat())));
    let small = c.get_export(ops::get_export::Params { id: "small".to_owned() }).await.unwrap();
    assert_eq!(small, ops::get_export::Response::Ok(b"zip".to_vec().into()));
    let none = c.get_export(ops::get_export::Params { id: "none".to_owned() }).await;
    assert_eq!(none.ok(), Some(ops::get_export::Response::NotFound), "the declared 404, whole");
    // `get_export_stream` answers the same `Response`, with the blob still arriving: one chunk at a time.
    let stream = c.get_export_stream(ops::get_export::Params { id: "big".to_owned() }).await.unwrap();
    let ops::get_export::Response::Ok(blob) = stream else { panic!("200 streams: {stream:?}") };
    let chunks: Vec<_> = futures_util::StreamExt::collect::<Vec<_>>(blob).await;
    let chunks: Vec<Vec<u8>> = chunks.into_iter().map(|c| c.unwrap().to_vec()).collect();
    assert_eq!(chunks, CHUNKS.map(<[u8]>::to_vec), "each chunk as the server sent it");
    let missing = c.get_export_stream(ops::get_export::Params { id: "none".to_owned() }).await;
    assert_matches!(missing, Ok(ops::get_export::Response::NotFound), "{missing:?}");
}

/// A `GET` of the manifest with these request headers through the server.
async fn get_manifest(
    server: &impl Fn(api::Request) -> Pending,
    headers: &[(&'static str, &'static str)],
) -> api::Response {
    let mut req = new_request("GET", "/exports/small/manifest".to_owned(), vec![]).unwrap();
    for (k, v) in headers {
        req.headers_mut().append(HeaderName::try_from(*k).unwrap(), HeaderValue::try_from((*v).to_owned()).unwrap());
    }
    server(req).await
}

#[tokio::test]
async fn a_get_the_client_already_holds_is_answered_304_without_a_body() {
    let server = server();
    let fresh = get_manifest(&server, &[]).await;
    assert_eq!(
        (fresh.status().as_u16(), fresh.headers().get("etag").and_then(|v| v.to_str().ok())),
        (200, Some(r#""v0""#))
    );
    let held = get_manifest(&server, &[("If-None-Match", r#"W/"v0""#)]).await;
    assert_eq!(held.status().as_u16(), 304);
    assert_eq!(
        (held.headers().get("content-type").map_or("", |v| v.to_str().unwrap_or("")), held.body().bytes()),
        ("", &b""[..])
    );
    assert_eq!(held.headers().get("etag").and_then(|v| v.to_str().ok()), Some(r#""v0""#), "a 304 keeps the validators");
    assert_eq!(get_manifest(&server, &[("If-None-Match", r#""v9""#)]).await.status().as_u16(), 200);
    assert_eq!(get_manifest(&server, &[("If-Modified-Since", LAST_MODIFIED)]).await.status().as_u16(), 304);
    assert_eq!(
        get_manifest(&server, &[("If-Modified-Since", "Sat, 05 Nov 2026 08:49:37 GMT")]).await.status().as_u16(),
        200
    );
}

#[tokio::test]
async fn a_replace_of_a_version_the_client_did_not_read_is_refused_412() {
    let c = client();
    let replace = async |if_match: &str| {
        let p = ops::replace_manifest::Params::new("small", vec!["a.csv".to_owned()]).if_match(if_match);
        c.replace_manifest(p).await.unwrap()
    };
    assert_eq!(replace(r#""v0""#).await, ops::replace_manifest::Response::NoContent);
    assert_eq!(replace(r#""v0""#).await, ops::replace_manifest::Response::PreconditionFailed, "v0 is gone");
    assert_eq!(replace(r#"W/"v1""#).await, ops::replace_manifest::Response::PreconditionFailed, "If-Match is strong");
    assert_eq!(replace("*").await, ops::replace_manifest::Response::NoContent);
}

#[tokio::test]
async fn the_client_reads_the_manifest_that_it_replaced() {
    let c = client();
    let files = vec!["orders.csv".to_owned(), "customers.csv".to_owned()];
    let replaced = c.replace_manifest(ops::replace_manifest::Params::new("small", files.clone()).if_match("*")).await;
    assert_eq!(replaced.unwrap(), ops::replace_manifest::Response::NoContent);
    let manifest = c.get_manifest(ops::get_manifest::Params::new("small".to_owned())).await.unwrap();
    let (etag, last_modified) = (Some(r#""v1""#.to_owned()), Some(LAST_MODIFIED.to_owned()));
    assert_eq!(manifest, ops::get_manifest::Response::Ok { body: files, etag, last_modified });
    let missing = c.get_manifest(ops::get_manifest::Params::new("none".to_owned())).await.unwrap();
    assert_eq!(missing, ops::get_manifest::Response::NotFound);
}

/// A `GET` of an export with these request headers through the server. Its streamed body is collected.
async fn get_export(id: &str, headers: &[(&'static str, &'static str)]) -> api::Response {
    let mut req = new_request("GET", format!("/exports/{id}"), vec![]).unwrap();
    for (k, v) in headers {
        req.headers_mut().append(HeaderName::try_from(*k).unwrap(), HeaderValue::try_from((*v).to_owned()).unwrap());
    }
    let (head, body) = server()(req).await.into_parts();
    api::Response::from_parts(head, Body::new(body.collect().await.unwrap()))
}

#[tokio::test]
async fn a_ranged_get_of_a_binary_body_gets_those_bytes_alone() {
    let whole = get_export("small", &[]).await;
    assert_eq!(
        (whole.status().as_u16(), whole.headers().get("accept-ranges").and_then(|v| v.to_str().ok())),
        (200, Some("bytes"))
    );
    let part = get_export("small", &[("Range", "bytes=1-")]).await;
    assert_eq!((part.status().as_u16(), part.body().bytes()), (206, &b"ip"[..]));
    assert_eq!(part.headers().get("content-range").and_then(|v| v.to_str().ok()), Some("bytes 1-2/3"));
    assert_eq!(part.headers().get("content-type").and_then(|v| v.to_str().ok()), Some("application/zip"));
    let past = get_export("small", &[("Range", "bytes=3-")]).await;
    assert_eq!(
        (past.status().as_u16(), past.headers().get("content-range").and_then(|v| v.to_str().ok())),
        (416, Some("bytes */3"))
    );
    // A file of known length is opened at the range.
    let resumed = get_export("archive", &[("Range", "bytes=16-")]).await;
    assert_eq!((resumed.status().as_u16(), resumed.body().bytes()), (206, &b"customers.csv"[..]));
    assert_eq!(resumed.headers().get("content-range").and_then(|v| v.to_str().ok()), Some("bytes 16-28/29"));
    let archive = get_export("archive", &[]).await;
    assert_eq!(
        (
            archive.status().as_u16(),
            archive.body().bytes(),
            archive.headers().get("accept-ranges").and_then(|v| v.to_str().ok())
        ),
        (200, ARCHIVE, Some("bytes"))
    );
    // A stream of unknown length is sent whole and says nothing of ranges.
    let streamed = get_export("big", &[("Range", "bytes=1-")]).await;
    let whole = CHUNKS.concat();
    assert_eq!(
        (
            streamed.status().as_u16(),
            streamed.body().bytes(),
            streamed.headers().get("accept-ranges").and_then(|v| v.to_str().ok())
        ),
        (200, whole.as_slice(), None)
    );
    // JSON is not cut whatever the client asks.
    let manifest = get_manifest(&server(), &[("Range", "bytes=0-1")]).await;
    assert_eq!(
        (manifest.status().as_u16(), manifest.headers().get("accept-ranges").and_then(|v| v.to_str().ok())),
        (200, None)
    );
}

mod malformed;

static FIXTURE: malformed::Fixture = malformed::Fixture {
    routes: &[
        (ops::get_export::METHOD, ops::get_export::PATH),
        (ops::get_manifest::METHOD, ops::get_manifest::PATH),
        (ops::replace_manifest::METHOD, ops::replace_manifest::PATH),
    ],
    segments: &["small", "big"],
    query_names: &[],
    header_names: &[],
};

proptest::proptest! {
    #![proptest_config(malformed::config())]

    #[test]
    fn malformed_requests_get_a_client_error(case in malformed::case(&FIXTURE)) {
        malformed::check(api::Server::new(Server::default()).into_service(), &case)?;
    }
}

/// A body declared as a range (`image/*`) goes out as the media type of the blob when it fits the range, else as
/// `application/octet-stream`. The client gets the blob back with the type it came as.
#[tokio::test]
async fn a_range_goes_out_as_the_media_type_of_the_blob() {
    let sent = async |id: &str| {
        let req = new_request("GET", format!("/exports/{id}/thumbnail"), vec![]).unwrap();
        server()(req).await.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_owned)
    };
    assert_eq!(sent("png").await.as_deref(), Some("image/png"));
    assert_eq!(sent("zip").await.as_deref(), Some("application/octet-stream"), "not an image");
    assert_eq!(sent("plain").await.as_deref(), Some("application/octet-stream"), "no type");
    let got = client().get_thumbnail(ops::get_thumbnail::Params { id: "png".to_owned() }).await.unwrap();
    let ops::get_thumbnail::Response::Ok(blob) = got;
    assert_eq!(blob.media(), Some("image/png"));
}

/// A list in one query parameter goes as `names=a,b` and comes back as the same list.
#[tokio::test]
async fn a_list_in_one_query_parameter_arrives_as_sent() {
    let names = vec!["summary".to_owned(), "photos".to_owned()];
    let got = client().count_sections(ops::count_sections::Params { id: "x".to_owned(), names }).await;
    assert!(matches!(got, Ok(ops::count_sections::Response::NoContent)), "{got:?}");
}

/// A required query value goes by name, and the client call accepts the builder once every required value is set.
#[tokio::test]
async fn a_required_query_value_goes_by_name() {
    let names = ["summary", "photos"].map(str::to_owned).to_vec();
    let got = client().count_sections(ops::count_sections::Params::builder().id("x").names(names)).await;
    assert!(matches!(got, Ok(ops::count_sections::Response::NoContent)), "{got:?}");
}
