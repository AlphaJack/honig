//! The catalog of a shop: the module that `cargo honig generate` writes from `openapi.yaml` and the handlers of its
//! operations.

pub mod api;
/// A client for the book supplier: a second module from `supplier.yaml`.
pub mod shipping;
pub mod telemetry;

use honig::http::StatusCode;
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use subtle::ConstantTimeEq as _;
use tokio::sync::broadcast;

use api::{operations as ops, types};

/// The API key of the staff when the shop is given no other: see [`Catalog::with_api_key`].
pub const API_KEY: &str = "secret";
/// The API key of a partner.
pub const PARTNER_KEY: &str = "partner";

// ANCHOR: catalog
/// The catalog in memory.
pub struct Catalog {
    api_key: Option<String>,
    products: Mutex<Products>,
    photos: Mutex<BTreeMap<i64, Photo>>,
    /// Each change to the products. Every client of the feed subscribes to it.
    changes: broadcast::Sender<types::ProductEvent>,
}

/// The products by ID. IDs count up from 0 and are never reused.
#[derive(Default)]
struct Products {
    next_id: i64,
    by_id: BTreeMap<i64, types::Product>,
}
// ANCHOR_END: catalog

/// A photo as it was uploaded, with its media type. Each upload is a new version, which the `ETag` names.
struct Photo {
    /// A clone shares the bytes: a download copies nothing.
    blob: api::Blob,
    version: u32,
}

impl Photo {
    fn etag(&self) -> String {
        format!("\"v{}\"", self.version)
    }
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            api_key: None,
            products: Mutex::default(),
            photos: Mutex::default(),
            // A client of the feed that falls this many changes behind skips the ones it missed.
            changes: broadcast::channel(64).0,
        }
    }
}

impl Catalog {
    /// Sets the API key of the staff. Without it the key is [`API_KEY`].
    #[must_use]
    pub fn with_api_key(mut self, key: String) -> Self {
        self.api_key = Some(key);
        self
    }

    /// How many products the catalog has.
    pub fn count(&self) -> usize {
        self.products().by_id.len()
    }

    /// The products, also after a handler panicked while it held them.
    fn products(&self) -> MutexGuard<'_, Products> {
        self.products.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The photos by product ID, also after a handler panicked while it held them.
    fn photos(&self) -> MutexGuard<'_, BTreeMap<i64, Photo>> {
        self.photos.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The product with this ID. `None` when it was deleted or never added.
    fn product(&self, id: i64) -> Option<types::Product> {
        self.products().by_id.get(&id).cloned()
    }

    /// Tells the clients of the feed that `product` was created or deleted. Without a client the change goes nowhere.
    fn changed(&self, event: types::ProductEventEvent, product: types::Product) {
        self.changes.send(types::ProductEvent { event, product }).ok();
    }
}

/// The `ETag` of the product `id`. A product never changes after it is created, and IDs are never reused, so its ID
/// names its only version.
fn etag(id: i64) -> String {
    format!("\"{id}\"")
}

impl api::Api for Catalog {
    // ANCHOR: verify
    type ApiKey = ();

    /// Checks the `X-API-Key` of a request: the roles that the key grants, or nobody (401).
    async fn verify_api_key(
        &self,
        key: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<(), ops::ApiKeyScope>>, api::ApiError> {
        // In constant time: the duration of the comparison says nothing about the key.
        let is = |expected: &str| bool::from(key.as_bytes().ct_eq(expected.as_bytes()));
        let scopes = if is(self.api_key.as_deref().unwrap_or(API_KEY)) {
            vec![ops::ApiKeyScope::Staff]
        } else if is(PARTNER_KEY) {
            vec![]
        } else {
            return Ok(None);
        };
        Ok(Some(api::Granted { value: (), scopes }))
    }
    // ANCHOR_END: verify

    // ANCHOR: error_response
    /// A request that the server refuses itself (no route, input that does not decode, a handler `Err`) in the shop's `Error`: the
    /// detail goes in `message`.
    fn error_response(rejection: api::Rejection) -> api::Response {
        rejection.json(&types::Error::new(rejection.message()))
    }
    // ANCHOR_END: error_response

    // ANCHOR: page
    /// One page of the catalog: at most `limit` products from the cursor on, and the cursor of the next page.
    async fn list_products(
        &self,
        params: ops::list_products::Params,
        _: ops::list_products::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::list_products::Result {
        let limit = params.limit.and_then(|n| usize::try_from(n.get()).ok()).unwrap_or(usize::MAX);
        // The cursor is the ID that the page starts at, as text. A client only sends back what it got.
        let start = match params.cursor {
            Some(cursor) => cursor
                .parse()
                .map_err(|_| api::ApiError::new(StatusCode::BAD_REQUEST, &types::Error::new("unknown cursor")))?,
            None => 0,
        };
        let products = self.products();
        let mut rest = products.by_id.range(start..);
        let body = rest.by_ref().take(limit).map(|(_, product)| product.clone()).collect();
        let x_next = rest.next().map(|(id, _)| id.to_string());
        Ok(ops::list_products::Response::Ok { body, x_next })
    }
    // ANCHOR_END: page

    // ANCHOR: create-product
    async fn create_product(
        &self,
        params: ops::create_product::Params,
        _: ops::create_product::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::create_product::Result {
        let mut products = self.products();
        let id = products.next_id;
        products.next_id += 1;
        let product = types::Product::from_request(params.body, id);
        products.by_id.insert(id, product.clone());
        drop(products);
        self.changed(types::ProductEventEvent::Created, product.clone());
        Ok(ops::create_product::Response::Created(product))
    }
    // ANCHOR_END: create-product

    // ANCHOR: get-product
    async fn get_product(
        &self,
        params: ops::get_product::Params,
        _: ops::get_product::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::get_product::Result {
        // With the `ETag`, Honig answers `304` itself to a client whose `If-None-Match` names it.
        Ok(match self.product(params.product_id) {
            Some(body) => ops::get_product::Response::Ok { body, etag: Some(etag(params.product_id)) },
            None => ops::get_product::Response::NotFound(types::Error::new("no such product")),
        })
    }
    // ANCHOR_END: get-product

    async fn delete_product(
        &self,
        params: ops::delete_product::Params,
        _: ops::delete_product::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::delete_product::Result {
        let Some(product) = self.products().by_id.remove(&params.product_id) else {
            return Ok(ops::delete_product::Response::NotFound(types::Error::new("no such product")));
        };
        self.changed(types::ProductEventEvent::Deleted, product);
        Ok(ops::delete_product::Response::NoContent)
    }

    // ANCHOR: export
    /// The catalog in the media type that the client prefers: JSON, or CSV.
    async fn export_products(
        &self,
        params: ops::export_products::Params,
        _: ops::export_products::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::export_products::Result {
        use ops::export_products::{Media, OkBody, Response};
        let products: Vec<types::Product> = self.products().by_id.values().cloned().collect();
        let body = match params.media {
            Media::Json => OkBody::Json(products),
            Media::Csv => OkBody::Csv(csv(&products)),
        };
        Ok(Response::Ok(body))
    }
    // ANCHOR_END: export

    // ANCHOR: download
    /// The photo in the image format it was uploaded in. `image/*` declares a range: the blob says which image it is.
    async fn get_product_photo(
        &self,
        params: ops::get_product_photo::Params,
        _: ops::get_product_photo::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::get_product_photo::Result {
        let photos = self.photos();
        let Some(photo) = photos.get(&params.product_id) else {
            return Ok(ops::get_product_photo::Response::NotFound);
        };
        Ok(ops::get_product_photo::Response::Ok { body: photo.blob.clone(), etag: Some(photo.etag()) })
    }
    // ANCHOR_END: download

    // ANCHOR: upload
    /// Stores a new version of the photo. A client that sends `If-Match` replaces only the version it read.
    async fn put_product_photo(
        &self,
        params: ops::put_product_photo::Params,
        _: ops::put_product_photo::Security<Self>,
        ctx: &api::Context<'_>,
    ) -> ops::put_product_photo::Result {
        let id = params.product_id;
        if self.product(id).is_none() {
            return Ok(ops::put_product_photo::Response::NotFound);
        }
        // 412 when `If-Match` names another version. `None`: no photo yet, which `If-Match: *` refuses.
        let check = |photos: &BTreeMap<i64, Photo>| {
            ctx.preconditions(photos.get(&id).map(Photo::etag).as_deref().map(honig::CacheValidators::etag))
        };
        // Before a byte of the upload arrives: a stale client sends no photo for nothing.
        check(&self.photos())?;
        // Every byte in memory, with the media type of the upload. A chunk past `max_body_bytes` is an `Err`: `?`
        // answers `413`.
        let blob = params.body.buffered().await?;
        let mut photos = self.photos();
        // Again: another upload may have stored a version while this one arrived.
        check(&photos)?;
        let version = photos.get(&id).map_or(1, |photo| photo.version + 1);
        photos.insert(id, Photo { blob, version });
        Ok(ops::put_product_photo::Response::NoContent)
    }
    // ANCHOR_END: upload

    // ANCHOR: live-feed
    /// Each change from now on. The shop keeps no history, so a client that reconnects gets the changes after it
    /// reconnected. The body ends when the shop stops, and its loop ends when the client leaves.
    async fn stream_product_events(
        &self,
        _: ops::stream_product_events::Params,
        _: ops::stream_product_events::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::stream_product_events::Result {
        use broadcast::error::RecvError;
        let mut changes = self.changes.subscribe();
        Ok(ops::stream_product_events::Response::Ok(api::Items::produce(|out| async move {
            loop {
                match changes.recv().await {
                    Ok(event) => out.send(event).await,
                    // This client was too slow and missed changes. It goes on with the next one.
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return,
                }
            }
        })))
    }
    // ANCHOR_END: live-feed
}

// ANCHOR: csv
// Only the ID, the kind and the name, to keep the example short.
/// The products as CSV: a header, then one row per product. A name is quoted, with its quotes doubled.
fn csv(products: &[types::Product]) -> String {
    let mut text = "id,kind,name\n".to_owned();
    for product in products {
        let (id, kind, name) = match product {
            types::Product::Jar(jar) => (jar.id, "jar", &jar.name),
            types::Product::Course(course) => (course.id, "course", &course.name),
        };
        text.push_str(&format!("{id},{kind},\"{}\"\n", name.replace('"', "\"\"")));
    }
    text
}
// ANCHOR_END: csv

#[cfg(test)]
mod tests {
    use super::*;

    /// A handler that panicked while it held the products leaves them usable: the next call still answers.
    #[test]
    fn the_catalog_answers_after_a_panic_that_held_its_products() {
        let catalog = Catalog::default();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = catalog.products();
            panic!("a handler panicked");
        }));
        assert!(panicked.is_err() && catalog.products.is_poisoned());
        assert_eq!(catalog.count(), 0);
    }
}
