//! The warehouse of the honey shop: a Swagger 2.0 description that an overlay fixes before the shop generates its client.

use honig::__private::new_response;
use honig::Body;
use honig::http::HeaderValue;
use honig::http::StatusCode;
use shop::warehouse::{self as api, operations as ops, types};

/// A client whose warehouse answers every request with `body`.
fn client_answering(body: &'static str) -> api::Client {
    api::Client::new(
        "",
        tower::service_fn(move |_: honig::Request| async move {
            let mut r = new_response(StatusCode::OK);
            r.headers_mut().insert("content-type", HeaderValue::from_static("application/json"));
            *r.body_mut() = Body::from(body.as_bytes().to_vec());
            Ok::<_, std::convert::Infallible>(r)
        }),
    )
    .unwrap()
}

/// The warehouse sends its jars as a number, as the overlay says, and its description says text.
#[tokio::test]
async fn the_stock_decodes_as_the_overlay_fixed_it() {
    let client = client_answering(r#"{"sku": "ACA-0500", "jars": 12}"#);
    let params = ops::get_stock::Params::new("ACA-0500".to_owned());
    let ops::get_stock::Response::Ok(stock) = client.get_stock(params).await.unwrap() else { panic!("not 200") };
    assert_eq!(stock, types::Stock { sku: "ACA-0500".to_owned(), jars: types::StockJars::new(12).unwrap() });
}
