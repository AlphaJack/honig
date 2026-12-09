//! Retries and caching on the client: a `reqwest-middleware` stack. We serve the shop over HTTP, make it fail when we
//! ask it to, and count the requests that reach it.

use honig::ReqwestMiddlewareTransport;
use honig::http::StatusCode;
use shop::Shop;
use shop::api::internal::{self as api, operations as ops, types};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// A client that keeps an in-memory HTTP cache and revalidates with `If-None-Match`. It retries transient failures
/// (a lost connection, 5xx, 429) of idempotent requests with exponential backoff.
fn retrying(base_url: &str) -> Result<api::Client, api::ClientError> {
    use http_cache_reqwest::{Cache, CacheMode, CacheOptions, HttpCache, HttpCacheOptions, MokaManager};
    let policy = reqwest_retry::policies::ExponentialBackoff::builder().build_with_max_retries(3);
    // A private cache: a shared one must not store the answer to a request with `Authorization`.
    let private = CacheOptions { shared: false, ..CacheOptions::default() };
    let options = HttpCacheOptions { cache_options: Some(private), ..HttpCacheOptions::default() };
    let cache = HttpCache { mode: CacheMode::Default, manager: MokaManager::default(), options };
    let stack = reqwest_middleware::ClientBuilder::new(reqwest::Client::new())
        .with(Cache(cache))
        .with(honig::IdempotentOnly(reqwest_retry::RetryTransientMiddleware::new_with_policy(policy)))
        .build();
    Ok(api::Client::new(base_url, ReqwestMiddlewareTransport::with_client(stack))?.with_bearer(shop::TOKEN))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The shop over HTTP. It answers the next request with `503` while `fail` is set. It counts what reaches it and
    // keeps the last `If-None-Match`.
    let fail = Arc::new(AtomicBool::new(false));
    let reached = Arc::new(AtomicU32::new(0));
    let condition = Arc::new(Mutex::new(None));
    let (failing, counting, conditions) = (Arc::clone(&fail), Arc::clone(&reached), Arc::clone(&condition));
    let server = api::Server::new(Shop::default())
        .operation_layer(tower::filter::FilterLayer::new(move |req: api::OperationRequest<Shop>| {
            counting.fetch_add(1, Ordering::Relaxed);
            let sent = req.headers().get("if-none-match").and_then(|value| value.to_str().ok());
            *conditions.lock().unwrap_or_else(PoisonError::into_inner) = sent.map(str::to_owned);
            if failing.swap(false, Ordering::Relaxed) {
                return Err(api::ApiError::new(StatusCode::SERVICE_UNAVAILABLE, &types::Error::new("starting up")));
            }
            Ok(req)
        }))
        .into_service();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base_url = format!("http://{}", listener.local_addr()?);
    tokio::spawn(axum::serve(listener, axum::Router::new().fallback_service(server)).into_future());
    let client = retrying(&base_url)?;
    let count = || reached.swap(0, Ordering::Relaxed);

    // A `GET` that fails once is sent again.
    fail.store(true, Ordering::Relaxed);
    let listed = client.list_products(ops::list_products::Params::new()).await?;
    println!("list:     {} after {} requests", if listed.into_result().is_ok() { "ok" } else { "failed" }, count());

    // A `POST` that fails is not: it might have placed an order. Sent again by us, it succeeds.
    fail.store(true, Ordering::Relaxed);
    let params = ops::create_product::Params::new(types::JarRequest::new("Acacia honey").into());
    let refused = client.create_product(&params).await?;
    let refused = matches!(refused, ops::create_product::Response::Default { .. });
    println!("create:   {} after {} request", if refused { "503" } else { "201" }, count());
    let product = client.create_product(&params).await?.into_result()?;
    println!("again:    {} has the id {}", product.name(), product.id());
    let png = api::Blob::from(vec![0x89, b'P', b'N', b'G']).with_media("image/png");
    client.put_product_photo(ops::put_product_photo::Params::new(product.id(), png)).await?.into_result()?;
    count();

    // The cache keeps the photo with its `ETag`. The second read revalidates it: the server answers `304`, and the
    // client gets the cached `200`.
    for read in ["first:", "second:"] {
        let photo = client.get_product_photo(product.id()).await?.into_result()?;
        let sent = condition.lock().unwrap_or_else(PoisonError::into_inner).take();
        let sent = sent.map_or_else(|| "no If-None-Match".to_owned(), |etag| format!("If-None-Match: {etag}"));
        println!("{read:<9} {}, sent {sent} ({} request)", photo.body.media().unwrap_or("no media type"), count());
    }
    Ok(())
}
