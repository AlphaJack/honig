//! Hand-written checks for the `multipart` fixture. They run against the module that `tests/regen.rs` keeps fresh.

use crate::support;

use honig::__private::multipart_encode;
use honig::__private::new_request;
use honig::__private::new_response;
use honig::Body;
use honig::http::HeaderValue;
use honig::http::StatusCode;
use honig::http::header;
use std::sync::{Arc, Mutex};

use e2e::v32_multipart::api::{self, operations as ops, types};

/// Keeps the params that the server decoded per operation.
#[derive(Default)]
struct Store {
    upload: Mutex<Option<ops::upload::Params>>,
    icon: Mutex<Option<ops::put_icon::Params>>,
    scan: Mutex<Option<ops::upload_scan::Params>>,
    deploy: Mutex<Option<ops::deploy::Params>>,
    batch: Mutex<Option<ops::add_batch::Params>>,
    order: Mutex<Option<ops::place_order::Params>>,
    quote: Mutex<Option<ops::request_quote::Params>>,
}

impl api::Api for Store {
    async fn upload(&self, req: ops::upload::Request) -> Result<ops::upload::Response, api::ApiError> {
        *self.upload.lock().unwrap() = Some(req.params);
        Ok(ops::upload::Response::Created)
    }
    async fn add_batch(&self, req: ops::add_batch::Request) -> Result<ops::add_batch::Response, api::ApiError> {
        *self.batch.lock().unwrap() = Some(req.params);
        Ok(ops::add_batch::Response::NoContent)
    }
    async fn deploy(&self, req: ops::deploy::Request) -> Result<ops::deploy::Response, api::ApiError> {
        *self.deploy.lock().unwrap() = Some(req.params);
        Ok(ops::deploy::Response::NoContent)
    }
    async fn place_order(&self, req: ops::place_order::Request) -> Result<ops::place_order::Response, api::ApiError> {
        *self.order.lock().unwrap() = Some(req.params);
        Ok(ops::place_order::Response::NoContent)
    }
    async fn request_quote(
        &self,
        req: ops::request_quote::Request,
    ) -> Result<ops::request_quote::Response, api::ApiError> {
        *self.quote.lock().unwrap() = Some(req.params);
        Ok(ops::request_quote::Response::NoContent)
    }
    async fn upload_scan(&self, req: ops::upload_scan::Request) -> Result<ops::upload_scan::Response, api::ApiError> {
        *self.scan.lock().unwrap() = Some(req.params);
        Ok(ops::upload_scan::Response::NoContent)
    }
    /// Every part is decoded before the handler runs: `params.body.name` is the text and `params.body.icon` the bytes.
    async fn put_icon(&self, req: ops::put_icon::Request) -> Result<ops::put_icon::Response, api::ApiError> {
        *self.icon.lock().unwrap() = Some(req.params);
        Ok(ops::put_icon::Response::NoContent)
    }
}
/// Sends a name and an icon as one `multipart/form-data` body. Each property of the schema is one part.
async fn send_icon(client: &api::Client, png: Vec<u8>) -> Result<ops::put_icon::Response, api::ClientError> {
    let body = types::builders::PutIconBody { icon: png }.name("logo").build();
    client.put_icon(ops::put_icon::Params::new(body)).await
}

#[tokio::test]
async fn a_form_with_a_file_reaches_the_handler_as_a_struct() {
    let store = Arc::new(Store::default());
    send_icon(&served(&store), vec![0x89, b'P', b'N', b'G']).await.unwrap();
    let got = store.icon.lock().unwrap().take().expect("handler ran").body;
    assert_eq!((got.name.as_deref(), got.icon), (Some("logo"), api::Binary::from(vec![0x89, b'P', b'N', b'G'])));
}

/// A client whose requests reach `store` through the server.
fn served(store: &Arc<Store>) -> api::Client {
    let service = api::Server::new(Arc::clone(store)).into_service();
    api::Client::new("", service).unwrap()
}

/// A part chosen as the second listed type (`image/jpeg`) reaches the handler as the bytes sent.
#[tokio::test]
async fn the_server_reads_a_part_sent_as_a_listed_type() {
    let store = Arc::new(Store::default());
    let body = types::builders::PutIconBody { icon: vec![0xFF, 0xD8, 0xFF] }.name("logo").build();
    let sent = ops::put_icon::Params::new(body.clone()).part_types(api::PartTypes::from([("icon", "image/jpeg")]));
    served(&store).put_icon(sent).await.unwrap();
    let got = store.icon.lock().unwrap().take().expect("handler ran");
    assert_eq!(got.body, body);
}

/// The server decodes a base64-encoded part (see `a_base64_field_travels_transfer_encoded`) back to its bytes.
#[tokio::test]
async fn a_base64_part_arrives_decoded() {
    let scan = types::builders::UploadScanBody { scan: vec![0, 1, 2, 0xFF] }.label("page 1").build();
    let store = Arc::new(Store::default());
    served(&store).upload_scan(ops::upload_scan::Params::new(scan.clone())).await.unwrap();
    assert_eq!(store.scan.lock().unwrap().take().map(|p| p.body), Some(scan));
}

/// Each part of a `multipart/mixed` body is an item, whatever the case of its `Content-Type`.
#[tokio::test]
async fn each_part_of_a_mixed_body_is_an_item() {
    let store = Arc::new(Store::default());
    let body = "--b\r\nContent-Type: Application/JSON\r\n\r\n{\"sku\": \"kb-01\", \"quantity\": 2}\r\n--b--\r\n";
    let mut req = new_request("POST", "/batches".to_owned(), vec![]).unwrap();
    req.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("multipart/mixed; boundary=b"));
    *req.body_mut() = Body::from(body);
    let resp = api::Server::new(Arc::clone(&store)).into_service().handle(req).await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT, "{}", String::from_utf8_lossy(resp.body().bytes()));
    let items = store.batch.lock().unwrap().take().map(|p| p.body);
    assert_eq!(items, Some(vec![types::AddBatchBodyItem::new("kb-01", 2)]));
}

/// A schemaless `multipart/form-data` body. Each part is a field of the map. Also no body at all.
#[tokio::test]
async fn a_schemaless_form_reaches_the_handler_as_a_map() {
    let store = Arc::new(Store::default());
    let fields: std::collections::BTreeMap<String, serde_json::Value> =
        [("env".to_owned(), serde_json::json!("prod")), ("note".to_owned(), serde_json::json!("a b"))].into();
    let sent = ops::deploy::Params::new().body(fields);
    served(&store).deploy(sent.clone()).await.unwrap();
    assert_eq!(store.deploy.lock().unwrap().take(), Some(sent));
    served(&store).deploy(ops::deploy::Params::new()).await.unwrap();
    assert_eq!(store.deploy.lock().unwrap().take(), Some(ops::deploy::Params::new()));
}

/// `icon: {}` with `contentType: image/png, image/jpeg` is bytes. It is sent as the first type
/// unless `part_types` picks another listed one. An unlisted one is refused.
#[tokio::test]
async fn a_part_goes_out_as_the_listed_type_the_caller_picks() {
    let sent: Arc<Mutex<Vec<u8>>> = Arc::default();
    let keep = sent.clone();
    let client = api::Client::new(
        "",
        support::loopback(move |req: api::Request| {
            *keep.lock().unwrap() = req.body().bytes().to_vec();
            async { new_response(StatusCode::NO_CONTENT) }
        }),
    )
    .unwrap();
    let body = types::PutIconBody::new(vec![0xFF, 0xD8, 0xFF]);
    let send =
        async |p: ops::put_icon::Params| client.put_icon(p).await.map(|_| part_head(&sent.lock().unwrap(), "icon"));
    let first = send(ops::put_icon::Params::new(body.clone())).await.unwrap();
    assert!(first.contains("Content-Type: image/png"), "{first}");
    let jpeg = ops::put_icon::Params::new(body.clone()).part_types(api::PartTypes::from([("icon", "image/jpeg")]));
    let chosen = send(jpeg).await.unwrap();
    assert!(chosen.contains("Content-Type: image/jpeg"), "{chosen}");
    let gif = ops::put_icon::Params::new(body).part_types(api::PartTypes::from([("icon", "image/gif")]));
    assert!(send(gif).await.is_err(), "image/gif is not listed");
}

fn params() -> ops::upload::Params {
    let body =
        types::builders::UploadBody { image: vec![0x89, b'P', b'N', b'G'], meta: types::UploadBodyMeta::new("gadget") }
            .bundle(types::builders::UploadBodyBundle {}.note("# scan").scan(vec![0x89, b'P']).build())
            .pages(vec!["one".to_owned(), "two".to_owned()])
            .build();
    ops::upload::builders::Params { image_x_checksum: "sha1-abcd", body }
        .meta_x_revision(7)
        .build()
        .expect("4 characters or more")
}

/// One part of a raw multipart body. Its head is found by `name="<part>"`.
fn part_head(body: &[u8], part: &str) -> String {
    let text = String::from_utf8_lossy(body);
    let (_, from_part) = text.split_once(&format!("name=\"{part}\"")).expect("part is sent");
    let head = from_part.split("\r\n\r\n").next().unwrap_or_default();
    format!("name=\"{part}\"{head}")
}

#[tokio::test]
async fn part_headers_travel_in_their_part() {
    let sent: Arc<Mutex<Vec<u8>>> = Arc::default();
    let keep = sent.clone();
    let client = api::Client::new(
        "",
        support::loopback(move |req: api::Request| {
            *keep.lock().unwrap() = req.body().bytes().to_vec();
            async { new_response(StatusCode::CREATED) }
        }),
    )
    .unwrap();
    client.upload(params()).await.unwrap();
    let body = sent.lock().unwrap().clone();
    let image = part_head(&body, "image");
    assert!(image.contains("X-Checksum: sha1-abcd"), "{image}");
    assert!(!image.contains("X-Revision"), "{image}");
    let meta = part_head(&body, "meta");
    assert!(meta.contains("X-Revision: 7"), "{meta}");
}

#[tokio::test]
async fn server_decodes_part_headers() {
    let store = Arc::new(Store::default());
    let service = api::Server::new(Arc::clone(&store)).into_service();
    let client = api::Client::new("", service).unwrap();
    client.upload(params()).await.unwrap();
    let got = store.upload.lock().unwrap().take().expect("handler ran");
    assert_eq!(got.image_x_checksum, "sha1-abcd");
    assert_eq!(got.meta_x_revision, Some(7));
}

#[tokio::test]
async fn missing_required_part_header_is_rejected() {
    // The body as the client encodes it without any part header.
    let (ct, body) = multipart_encode(&params().body, &[("image", "image/png"), ("meta", "application/json")]).unwrap();
    let mut req = new_request("POST", "/photos".to_owned(), vec![]).unwrap();
    req.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::try_from(ct).unwrap());
    *req.body_mut() = Body::from(body);
    let resp = api::Server::new(Store::default()).into_service().handle(req).await;
    assert_eq!(resp.status().as_u16(), 400, "{}", String::from_utf8_lossy(resp.body().bytes()));
}

#[tokio::test]
async fn a_multipart_part_nests_its_own_parts() {
    let sent: Arc<Mutex<Vec<u8>>> = Arc::default();
    let keep = sent.clone();
    let client = api::Client::new(
        "",
        support::loopback(move |req: api::Request| {
            *keep.lock().unwrap() = req.body().bytes().to_vec();
            async { new_response(StatusCode::CREATED) }
        }),
    )
    .unwrap();
    client.upload(params()).await.unwrap();
    let body = String::from_utf8_lossy(&sent.lock().unwrap()).into_owned();
    // `bundle` is one `multipart/mixed` part whose own parts follow the nested `encoding`.
    let bundle = part_head(body.as_bytes(), "bundle");
    assert!(bundle.contains("Content-Type: multipart/mixed; boundary="), "{bundle}");
    assert!(body.contains("name=\"note\"\r\nContent-Type: text/markdown"), "{body}");
    assert!(body.contains("Content-Type: image/png"), "{body}");
    // `pages`: one positional part per item. The first goes by `prefixEncoding` and the rest by `itemEncoding`.
    assert!(body.contains("Content-Type: text/markdown\r\n\r\none\r\n"), "{body}");
    assert!(body.contains("Content-Type: text/plain\r\n\r\ntwo\r\n"), "{body}");
}

#[tokio::test]
async fn nested_parts_decode_back() {
    let store = Arc::new(Store::default());
    let service = api::Server::new(Arc::clone(&store)).into_service();
    let client = api::Client::new("", service).unwrap();
    client.upload(params()).await.unwrap();
    let got = store.upload.lock().unwrap().take().expect("handler ran");
    assert_eq!(got.body.bundle, params().body.bundle);
    assert_eq!(got.body.pages, params().body.pages);
}

/// `contentEncoding: base64` on a multipart field: the part goes out base64 with its `Content-Transfer-Encoding`.
#[tokio::test]
async fn a_base64_field_travels_transfer_encoded() {
    let sent: Arc<Mutex<Vec<u8>>> = Arc::default();
    let keep = sent.clone();
    let client = api::Client::new(
        "",
        support::loopback(move |req: api::Request| {
            *keep.lock().unwrap() = req.body().bytes().to_vec();
            async { new_response(StatusCode::NO_CONTENT) }
        }),
    )
    .unwrap();
    let body = types::UploadScanBody::new(b"hello".to_vec());
    client.upload_scan(ops::upload_scan::Params::new(body)).await.unwrap();
    let text = String::from_utf8_lossy(&sent.lock().unwrap()).into_owned();
    let scan = part_head(text.as_bytes(), "scan");
    assert!(scan.contains("Content-Transfer-Encoding: base64"), "{scan}");
    assert!(text.contains("\r\n\r\naGVsbG8=\r\n"), "{text}");
}

/// A part header has the limits of its schema: `X-Checksum` needs at least 4 characters. Only a valid one is a value
/// of its type.
#[test]
fn a_part_header_is_checked_against_its_schema() {
    assert_eq!(types::UploadImageXChecksum::try_from("abcd").map(String::from), Ok("abcd".to_owned()));
    assert_eq!(
        types::UploadImageXChecksum::try_from("abc").map_err(|e| e.to_string()),
        Err("at least 4 characters required, found 3".to_owned())
    );
}

/// A part declared JSON travels as JSON and decodes back into the list it holds. A quantity under its `minimum` in the
/// JSON part is refused.
#[tokio::test]
async fn a_json_part_decodes_into_its_list() {
    let store = Arc::new(Store::default());
    let service = api::Server::new(Arc::clone(&store)).into_service();
    let client = api::Client::new("", service.clone()).unwrap();
    let line = types::builders::RequestQuoteBodyLinesItem { sku: "MUG-1", quantity: 2 }.build().unwrap();
    let body = types::RequestQuoteBody::new("Anne", vec![line]);
    client.request_quote(ops::request_quote::Params::new(body.clone())).await.unwrap();
    assert_eq!(store.quote.lock().unwrap().take().expect("handler ran").body, body);
    let mut req = new_request("POST", "/quotes".to_owned(), vec![]).unwrap();
    req.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("multipart/form-data; boundary=b"));
    *req.body_mut() = Body::from(
        b"--b\r\nContent-Disposition: form-data; name=\"buyer\"\r\n\r\nAnne\r\n--b\r\nContent-Disposition: form-data; \
          name=\"lines\"\r\nContent-Type: application/json\r\n\r\n[{\"sku\":\"MUG-1\",\"quantity\":0}]\r\n--b--\r\n"
            .to_vec(),
    );
    assert_eq!(service.handle(req).await.status(), StatusCode::BAD_REQUEST);
}

/// RFC 2046 section 5.1.1 allows no `@` in a boundary, quoted or not.
#[tokio::test]
async fn a_boundary_with_an_invalid_character_is_a_bad_request() {
    let service = api::Server::new(Arc::new(Store::default())).into_service();
    for (boundary, delimiter, status) in [
        ("b", "b", StatusCode::NO_CONTENT),
        ("a@b", "a@b", StatusCode::BAD_REQUEST),
        ("\"a@b\"", "a@b", StatusCode::BAD_REQUEST),
    ] {
        let mut req = new_request("POST", "/quotes".to_owned(), vec![]).unwrap();
        let content_type = format!("multipart/form-data; boundary={boundary}");
        req.headers_mut().insert(header::CONTENT_TYPE, content_type.parse().unwrap());
        *req.body_mut() = Body::from(
            format!(
                "--{delimiter}\r\nContent-Disposition: form-data; name=\"buyer\"\r\n\r\nAnne\r\n--{delimiter}\r\n\
                 Content-Disposition: form-data; name=\"lines\"\r\nContent-Type: application/json\r\n\r\n\
                 [{{\"sku\":\"MUG-1\",\"quantity\":2}}]\r\n--{delimiter}--\r\n"
            )
            .into_bytes(),
        );
        assert_eq!(service.handle(req).await.status(), status, "{boundary}");
    }
}
