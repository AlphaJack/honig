//! The most specific matching path template decides. It gives its operation for the
//! method or else 405 that lists only its own methods.

use honig::__private::new_request;
use honig::http::HeaderValue;
use honig::http::header::{ACCEPT, HOST};

use e2e::v32_routing::api::{self, operations as ops};

/// The language of an answer to a request that asks for none.
const DEFAULT_LANG: &str = "en";

/// `heavy`: `search_orders` keeps a large buffer across an `await` as the state of a real handler can.
struct Server {
    heavy: bool,
}

impl api::Api for Server {
    async fn receipt_in_two_media(
        &self,
        req: ops::receipt_in_two_media::Request,
    ) -> Result<ops::receipt_in_two_media::Response, api::ApiError> {
        let receipt = match req.params.media_type {
            ops::receipt_in_two_media::MediaType::Json => ops::responses::ReceiptBoth::Json(api::types::Receipt::new()),
            ops::receipt_in_two_media::MediaType::Plain => ops::responses::ReceiptBoth::Plain("r-1".to_owned()),
        };
        Ok(ops::receipt_in_two_media::Response::Ok(receipt))
    }
    async fn receipt_in_one_media(
        &self,
        req: ops::receipt_in_one_media::Request,
    ) -> Result<ops::receipt_in_one_media::Response, api::ApiError> {
        Ok(ops::receipt_in_one_media::Response::Ok(receipt(req.params.id)))
    }
    async fn own_receipt(&self, req: ops::own_receipt::Request) -> Result<ops::own_receipt::Response, api::ApiError> {
        Ok(ops::own_receipt::Response::Ok(receipt(req.params.id)))
    }
    async fn search_orders(
        &self,
        _: ops::search_orders::Request,
    ) -> Result<ops::search_orders::Response, api::ApiError> {
        let heavy = self.heavy;
        if heavy {
            #[expect(clippy::large_stack_arrays, reason = "the future holds a large buffer across an await")]
            let buffer = [7u8; 64 * 1024];
            std::future::ready(()).await;
            assert_eq!(buffer[buffer.len() - 1], 7);
        }
        Ok(ops::search_orders::Response::NoContent)
    }
    async fn update_order(
        &self,
        req: ops::update_order::Request,
    ) -> Result<ops::update_order::Response, api::ApiError> {
        Ok(ops::update_order::Response::Ok(req.params.id))
    }
    async fn status_at(&self, req: ops::status_at::Request) -> Result<ops::status_at::Response, api::ApiError> {
        Ok(ops::status_at::Response::Ok(req.params.lang.unwrap_or_else(|| DEFAULT_LANG.to_owned())))
    }
    async fn status_by_key(
        &self,
        req: ops::status_by_key::Request,
    ) -> Result<ops::status_by_key::Response, api::ApiError> {
        Ok(ops::status_by_key::Response::Ok(req.params.key))
    }
    async fn latest_meta(&self, req: ops::latest_meta::Request) -> Result<ops::latest_meta::Response, api::ApiError> {
        Ok(ops::latest_meta::Response::Ok(req.params.lang.unwrap_or_else(|| DEFAULT_LANG.to_owned())))
    }
    async fn file_raw(&self, req: ops::file_raw::Request) -> Result<ops::file_raw::Response, api::ApiError> {
        Ok(ops::file_raw::Response::Ok(req.params.dir))
    }
    async fn file_ext(&self, req: ops::file_ext::Request) -> Result<ops::file_ext::Response, api::ApiError> {
        Ok(ops::file_ext::Response::Ok(format!("{}|{}", req.params.name, req.params.ext)))
    }
    async fn mix_literal_tail(
        &self,
        req: ops::mix_literal_tail::Request,
    ) -> Result<ops::mix_literal_tail::Response, api::ApiError> {
        Ok(ops::mix_literal_tail::Response::Ok(req.params.a))
    }
    async fn mix_mixed_tail(
        &self,
        req: ops::mix_mixed_tail::Request,
    ) -> Result<ops::mix_mixed_tail::Response, api::ApiError> {
        Ok(ops::mix_mixed_tail::Response::Ok(format!("{}|{}|{}", req.params.a, req.params.b, req.params.c)))
    }
    async fn mix_var_tail(
        &self,
        req: ops::mix_var_tail::Request,
    ) -> Result<ops::mix_var_tail::Response, api::ApiError> {
        Ok(ops::mix_var_tail::Response::Accepted(format!("{}|{}", req.params.a, req.params.c)))
    }
}

/// The receipt `id`, or one without an id.
fn receipt(id: Option<i64>) -> api::types::Receipt {
    id.map_or_else(api::types::Receipt::new, |id| api::types::builders::Receipt {}.id(id).build())
}

async fn send(method: &'static str, path: &str) -> api::Response {
    api::Server::new(Server { heavy: false })
        .into_service()
        .handle(new_request(method, path.to_owned(), vec![]).unwrap())
        .await
}

/// Each operation's future is boxed: the future `handle` returns stays small however large a handler's is (64 KiB
/// here).
#[tokio::test]
async fn a_large_handler_future_stays_off_the_stack() {
    let service = api::Server::new(Server { heavy: true }).into_service();
    let answer = service.handle(new_request("GET", "/orders/search".to_owned(), vec![]).unwrap());
    let size = size_of_val(&answer);
    assert!(size < 16 * 1024, "the request's future is {size} bytes");
    assert_eq!(answer.await.status().as_u16(), 204);
}

/// The boxed future of a request keeps no copy of what it consumed: not the request beside the head it split it into, not
/// the request beside the call of the layers it moved into.
#[tokio::test]
async fn the_boxed_future_of_a_request_stores_what_it_serves_once() {
    let mut service = api::Server::new(Server { heavy: false }).into_service();
    let mut request = new_request("GET", "/orders/search".to_owned(), vec![]).unwrap();
    request.headers_mut().insert(HOST, HeaderValue::from_static("shop.example.com"));
    let answer = tower::Service::call(&mut service, request);
    let size = size_of_val(&*answer);
    assert!(size < 1536, "the boxed future is {size} bytes");
    assert_eq!(answer.await.unwrap().status().as_u16(), 204);
}

#[tokio::test]
async fn a_literal_template_shadows_a_variable_one_for_other_methods() {
    let r = send("POST", "/orders/search").await;
    assert_eq!(r.status().as_u16(), 405, "not `update_order` with id `search`");
    assert_eq!(r.headers().get("allow").and_then(|v| v.to_str().ok()), Some("GET, HEAD, OPTIONS"));
}

#[tokio::test]
async fn a_405_lists_only_the_matching_template_methods() {
    let r = send("POST", "/status/@").await;
    assert_eq!(r.status().as_u16(), 405);
    assert_eq!(r.headers().get("allow").and_then(|v| v.to_str().ok()), Some("GET, HEAD, OPTIONS"), "not `GET, GET`");
}

/// RFC 9110 section 9.3.7: an `OPTIONS` of a path that declares none gets `204` with the methods of the path. One
/// of no path is still `404`.
#[tokio::test]
async fn an_options_lists_the_methods_of_the_path() {
    let r = send("OPTIONS", "/orders/search").await;
    assert_eq!((r.status().as_u16(), r.body().len()), (204, 0));
    assert_eq!(r.headers().get("allow").and_then(|v| v.to_str().ok()), Some("GET, HEAD, OPTIONS"));
    assert_eq!(send("OPTIONS", "/nowhere/at/all").await.status().as_u16(), 404);
}

/// RFC 9112 section 3.2: a target that is not a path is `400`, except an `OPTIONS` of the whole server (`*`), which
/// gets `204`. RFC 9110 section 15.6.2: a method that no operation declares is `501`, on a path or not.
#[tokio::test]
async fn a_target_or_a_method_that_no_operation_can_take_is_refused() {
    let status = |method, target: &'static str| async move { send(method, target).await.status().as_u16() };
    assert_eq!(status("GET", "*").await, 400);
    assert_eq!(status("CONNECT", "orders.example.com:443").await, 400);
    let whole = send("OPTIONS", "*").await;
    assert_eq!((whole.status().as_u16(), whole.headers().get("allow")), (204, None));
    assert_eq!(status("FETCHALLTHEORDERSNOW", "/orders/search").await, 501);
    assert_eq!(status("FETCHALLTHEORDERSNOW", "/nowhere").await, 501);
    assert_eq!(status("POST", "/orders/search").await, 405, "an operation of another path declares `POST`");
}

/// RFC 9110 section 9.1: a server supports `HEAD` wherever it supports `GET`. A `HEAD` reaches the `GET` operation.
/// Its answer has the headers without the body, and a body in memory keeps its length as `Content-Length`.
#[tokio::test]
async fn a_head_reaches_the_get_operation_and_gets_no_body() {
    assert_eq!(send("HEAD", "/orders/search").await.status().as_u16(), 204);
    let get = send("GET", "/nowhere").await;
    let head = send("HEAD", "/nowhere").await;
    assert_eq!((get.status().as_u16(), head.status().as_u16()), (404, 404));
    assert_eq!(head.body().len(), 0);
    assert_eq!(
        head.headers().get("content-length").and_then(|v| v.to_str().ok()),
        Some(get.body().len().to_string().as_str())
    );
    let refused = send("HEAD", "/orders/x").await;
    assert_eq!(refused.status().as_u16(), 405, "a path without `GET` has no `HEAD`");
    assert_eq!(
        (refused.headers().get("allow").and_then(|v| v.to_str().ok()), refused.body().len()),
        (Some("POST, OPTIONS"), 0)
    );
}

#[tokio::test]
async fn encoded_unreserved_characters_match_literals() {
    assert_eq!(send("GET", "/orders/%73earch").await.status().as_u16(), 204, "`%73` is `s`");
    assert_eq!(send("POST", "/orders/%73earch").await.status().as_u16(), 405);
    // `@` is reserved. `%40` is data. So it reaches the variable decoded.
    let r = send("GET", "/status/%40").await;
    assert_eq!((r.status().as_u16(), r.body().bytes()), (200, &b"\"@\""[..]));
}

#[tokio::test]
async fn each_template_still_reaches_its_operation() {
    assert_eq!(send("GET", "/orders/search").await.status().as_u16(), 204);
    let r = send("POST", "/orders/o1").await;
    assert_eq!((r.status().as_u16(), r.body().bytes()), (200, &b"\"o1\""[..]));
    let r = send("GET", "/status/@?lang=de").await;
    assert_eq!((r.status().as_u16(), r.body().bytes()), (200, &b"\"de\""[..]));
    let r = send("GET", "/status/k1").await;
    assert_eq!((r.status().as_u16(), r.body().bytes()), (200, &b"\"k1\""[..]));
    assert_eq!(send("GET", "/nowhere").await.status().as_u16(), 404);
}

/// 3.2 section 4.4 / section 4.8: a request URL is the server URL followed by the path,
/// so the server's base path comes first on the wire.
#[tokio::test]
async fn requests_under_a_server_base_path_are_routed() {
    assert_eq!(send("GET", "/api/v1/orders/search").await.status().as_u16(), 204);
    assert_eq!(send("GET", "/api/v2/orders/search").await.status().as_u16(), 204, "every enum value of the variable");
    assert_eq!(send("GET", "/api/v3/orders/search").await.status().as_u16(), 404, "not a value of the variable");
    // `/orders` is also a base path. Yet `/orders/search` is a spec path itself.
    assert_eq!(send("GET", "/orders/search").await.status().as_u16(), 204);
    assert_eq!(send("GET", "/orders/orders/search").await.status().as_u16(), 204, "base `/orders` + `/orders/search`");
    assert_eq!(send("GET", "/apix/v1/orders/search").await.status().as_u16(), 404, "a prefix must end at a segment");
}

#[tokio::test]
async fn a_literal_dead_end_falls_back_to_the_variable_beside_it() {
    let r = send("GET", "/files/latest/meta").await;
    assert_eq!((r.status().as_u16(), r.body().bytes()), (200, &b"\"en\""[..]), "the default language");
    let r = send("GET", "/files/latest/raw").await;
    assert_eq!(
        (r.status().as_u16(), r.body().bytes()),
        (200, &b"\"latest\""[..]),
        "`latest` has no `raw`: `{{dir}}` matches it"
    );
}

#[tokio::test]
async fn a_mixed_segment_captures_each_variable() {
    let r = send("GET", "/files/report.json").await;
    assert_eq!((r.status().as_u16(), r.body().bytes()), (200, &b"\"report|json\""[..]));
    // The first variable is the longest that still lets the rest match.
    let r = send("GET", "/files/a.b.json").await;
    assert_eq!((r.status().as_u16(), r.body().bytes()), (200, &b"\"a.b|json\""[..]));
    assert_eq!(send("GET", "/files/report").await.status().as_u16(), 404, "no `.`: neither template matches");
}

#[tokio::test]
async fn a_variable_never_matches_an_empty_segment() {
    assert_eq!(send("GET", "/status/").await.status().as_u16(), 404);
    assert_eq!(send("GET", "/files//raw").await.status().as_u16(), 404);
    assert_eq!(send("GET", "/status/k1/").await.status().as_u16(), 404, "a trailing `/` is another path");
}

#[tokio::test]
async fn among_mixed_siblings_the_most_specific_template_wins() {
    // `/m/{a}.{b}/y-{c}` (mixed, mixed) beats `/m/{a}.json/{c}` (mixed, variable)
    // although `{a}.json` comes first among the siblings.
    let r = send("GET", "/m/f.json/y-1").await;
    assert_eq!((r.status().as_u16(), r.body().bytes()), (200, &b"\"f|json|1\""[..]));
    let r = send("GET", "/m/f.json/x").await;
    assert_eq!((r.status().as_u16(), r.body().bytes()), (200, &b"\"f\""[..]));
    let r = send("GET", "/m/f.json/z").await;
    assert_eq!((r.status().as_u16(), r.body().bytes()), (202, &b"\"f|z\""[..]));
}

/// Generic tower layers fit between routing and the operations: their `BoxError` becomes an `ApiError`.
#[tokio::test]
async fn generic_tower_layers_fit_between_routing_and_the_operations() {
    let service = api::Server::new(Server { heavy: false })
        .operation_layer(tower::load_shed::LoadShedLayer::new())
        .operation_layer(tower::limit::ConcurrencyLimitLayer::new(1))
        .into_service();
    let r = service.handle(new_request("GET", "/orders/search".to_owned(), vec![]).unwrap()).await;
    assert_eq!(r.status().as_u16(), 204);
}

/// A request reaches the operation that the server routed and checked, with the path variables that it routed, even
/// when a layer rewrites its target on the way.
#[tokio::test]
async fn a_layer_that_rewrites_the_target_does_not_reroute() {
    let rewrite = tower::util::MapRequestLayer::new(|mut r: api::OperationRequest| {
        *r.uri_mut() = "/orders/search".parse().unwrap();
        r
    });
    let service = api::Server::new(Server { heavy: false }).operation_layer(rewrite).into_service();
    let request = new_request("GET", "/status/abc".to_owned(), vec![]).unwrap();
    let r = service.handle(request).await;
    assert_eq!(r.status().as_u16(), 200, "`statusByKey`, as routed, not `searchOrders`");
    assert_eq!(r.body().bytes(), b"\"abc\"");
}

/// Returns the status code of the answer to `request`, sent as bytes to the server under hyper.
async fn status_on_the_wire(request: &[u8]) -> String {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let service =
        hyper_util::service::TowerToHyperService::new(api::Server::new(Server { heavy: false }).into_service());
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let io = hyper_util::rt::TokioIo::new(stream);
        hyper::server::conn::http1::Builder::new().serve_connection(io, service).await
    });
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream.write_all(request).await.unwrap();
    let mut answer = vec![0; 64];
    let n = stream.read(&mut answer).await.unwrap();
    String::from_utf8_lossy(&answer[..n]).split(' ').nth(1).unwrap_or_default().to_owned()
}

/// RFC 9112 section 3.2: an HTTP/1.1 request with no `Host`, more than one, or one that is not a host and an optional
/// port is `400`. An empty one passes beside a target that carries the authority, and HTTP/1.0 needs none.
#[tokio::test]
async fn an_http_1_1_request_needs_one_host() {
    let get = |target: &str, hosts: &str| format!("GET {target} HTTP/1.1\r\n{hosts}\r\n").into_bytes();
    let refused = [
        "",
        "Host: shop.example\r\nHost: shop.example\r\n",
        "Host: shop.example\r\nHost: admin.example\r\n",
        "Host: shop.example, admin.example\r\n",
        "Host: \r\n",
        "Host: buyer@shop.example:8080\r\n",
        "Host: shop.example:8080/orders\r\n",
        "Host: shop.example:http\r\n",
        "Host: [::1\r\n",
    ];
    for hosts in refused {
        assert_eq!(status_on_the_wire(&get("/orders/search", hosts)).await, "400", "{hosts:?}");
    }
    let host = |name: &str| format!("Host: {name}\r\n");
    for name in ["shop.example:8080", "shop.example:", "127.0.0.1", "[::1]:8080", "[v1.shop]", "shop%2Dexample"] {
        assert_eq!(status_on_the_wire(&get("/orders/search", &host(name))).await, "204", "{name}");
    }
    assert_eq!(status_on_the_wire(&get("http://shop.example/orders/search", "Host: \r\n")).await, "204");
    assert_eq!(status_on_the_wire(b"GET /orders/search HTTP/1.0\r\n\r\n").await, "204");
}

/// RFC 3986 section 2: a target with a byte outside ASCII is `400`. Its percent-encoded form routes.
#[tokio::test]
async fn a_target_with_a_byte_outside_ascii_is_refused() {
    let host = "HTTP/1.1\r\nHost: shop.example\r\n\r\n";
    assert_eq!(status_on_the_wire(format!("GET /status/caf\u{e9} {host}").as_bytes()).await, "400");
    assert_eq!(status_on_the_wire(format!("GET /status/k1?note=caf\u{e9} {host}").as_bytes()).await, "400");
    assert_eq!(status_on_the_wire(format!("GET /status/caf%C3%A9 {host}").as_bytes()).await, "200");
}

/// A crate without a client serves a shared response of two media types and one of its own.
#[tokio::test]
async fn a_server_without_a_client_answers_with_shared_and_own_responses() {
    let receipts = [
        ("/api/v1/receipts/both", "text/plain", "r-1"),
        ("/api/v1/receipts/both", "application/json", "{}"),
        ("/api/v1/receipts/one", "application/json", "{}"),
        ("/api/v1/receipts/one?id=7", "application/json", r#"{"id":7}"#),
        ("/api/v1/receipts/own", "application/json", "{}"),
        ("/api/v1/receipts/own?id=8", "application/json", r#"{"id":8}"#),
    ];
    for (path, accept, body) in receipts {
        let mut req = new_request("GET", path.to_owned(), vec![]).unwrap();
        req.headers_mut().insert(ACCEPT, HeaderValue::from_static(accept));
        let resp = api::Server::new(Server { heavy: false }).into_service().handle(req).await;
        assert_eq!(resp.status(), 200, "{path}");
        assert_eq!(resp.body().bytes(), body.as_bytes(), "{path}");
    }
}
