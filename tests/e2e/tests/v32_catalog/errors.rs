//! A refused request: its body names the pointer and the rule, never the value that it refuses.

use crate::{Shop, api};
use honig::Body;
use honig::http::Request;

/// The body of the catalog's answer to a request with the API key of the staff.
async fn answer(method: &str, uri: &str, body: &'static str) -> String {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", "Bearer secret")
        .header("content-type", "application/json")
        .body(Body::from(body.as_bytes().to_vec()))
        .unwrap();
    let resp = api::Server::new(Shop::default()).into_service().handle(req).await;
    String::from_utf8_lossy(resp.body().bytes()).into_owned()
}

/// A wrong JSON type, a query value that is not a number and a number past its bound: each body has the pointer and
/// the rule. The value with its marker word stays out: it can be a password sent in the wrong field.
#[tokio::test]
async fn a_refusal_never_repeats_the_refused_value() {
    for (method, uri, body, rule) in [
        (
            "POST",
            "/api/internal/v1/products",
            r#"{"kind": "course", "name": "Beekeeping course", "seats": "many-SECRET"}"#,
            "expected i32",
        ),
        ("GET", "/api/internal/v1/products?limit=SECRET-9999", "", "is not a number in the range of `int32`"),
        ("GET", "/api/internal/v1/products?limit=5000", "", "is greater than the maximum 100"),
    ] {
        let refused = answer(method, uri, body).await;
        assert!(refused.contains(rule), "{refused}");
        assert!(!refused.contains("SECRET") && !refused.contains("5000"), "{refused}");
    }
}
