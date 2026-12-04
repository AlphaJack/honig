//! The lab of the honey shop: a certificate as PDF that a download resumes with a range request.

use honig::__private::new_response;
use honig::Body;
use honig::http::HeaderValue;
use shop::lab::{self as api, operations as ops};

/// A lab that keeps one certificate and answers a `Range: bytes=<first>-` with the bytes from `first` on.
async fn lab(req: honig::Request) -> Result<honig::Response, std::convert::Infallible> {
    const PDF: &[u8] = b"%PDF-1.7 certificate of batch 42";
    let first = req
        .headers()
        .get("range")
        .and_then(|v| v.to_str().ok()?.strip_prefix("bytes=")?.strip_suffix('-')?.parse().ok());
    let mut r = new_response(if first.is_some() { 206 } else { 200 });
    let first: usize = first.unwrap_or(0);
    r.headers_mut().insert("content-type", HeaderValue::from_static("application/pdf"));
    if first > 0 {
        let range = format!("bytes {first}-{}/{}", PDF.len() - 1, PDF.len());
        r.headers_mut().insert("content-range", HeaderValue::try_from(range).unwrap());
    }
    *r.body_mut() = Body::from(PDF[first..].to_vec());
    Ok(r)
}

// ANCHOR: resume
/// A download that stopped after 9 bytes asks for the rest and gets it as `206` with its `Content-Range`.
#[tokio::test]
async fn a_certificate_download_resumes_with_a_range() {
    let client = api::Client::new("", tower::service_fn(lab)).unwrap();
    let mut params = ops::get_certificate::Params::new("42".to_owned());
    params.range = Some("bytes=9-".to_owned());
    let response = client.get_certificate(params).await.unwrap();
    let ops::get_certificate::Response::PartialContent { body, content_range } = response else { panic!("not 206") };
    assert_eq!(content_range, "bytes 9-31/32");
    assert_eq!(body.collect().await.unwrap(), b"certificate of batch 42");
}
// ANCHOR_END: resume
