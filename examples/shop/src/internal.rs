//! The internal API: the products, their photos and their stock, for the services and the staff tools of the shop.

use honig::http::StatusCode;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use subtle::ConstantTimeEq as _;
use tokio::sync::broadcast;

use crate::api::internal::{self as api, operations as ops, types};
use crate::{Label, SERVICE_TOKEN, Shop, TOKEN, digest, lock};

// ANCHOR: catalog
/// The products, their photos and their stock, in memory.
pub(crate) struct Catalog {
    products: Mutex<Products>,
    photos: Mutex<BTreeMap<i64, Photo>>,
    /// Each change to the products. Every client of the feed subscribes to it.
    changes: broadcast::Sender<types::ProductEvent>,
    /// The ID of the next export. IDs count up from 0.
    next_export: AtomicI64,
}

/// The products by ID. IDs count up from 0 and are never reused.
#[derive(Default)]
pub(crate) struct Products {
    next_id: i64,
    pub(crate) by_id: BTreeMap<i64, types::Product>,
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
            products: Mutex::default(),
            photos: Mutex::default(),
            // A client of the feed that falls this many changes behind skips the ones it missed.
            changes: broadcast::channel(64).0,
            next_export: AtomicI64::new(0),
        }
    }
}

impl Catalog {
    /// How many products the catalog has.
    pub(crate) fn count(&self) -> usize {
        self.products().by_id.len()
    }

    /// The products, also after a handler panicked while it held them.
    pub(crate) fn products(&self) -> MutexGuard<'_, Products> {
        self.products.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The photos by product ID, also after a handler panicked while it held them.
    fn photos(&self) -> MutexGuard<'_, BTreeMap<i64, Photo>> {
        self.photos.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The product with this ID. `None` when it was deleted or never added.
    pub(crate) fn product(&self, id: i64) -> Option<types::Product> {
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

impl api::Api for Shop {
    // ANCHOR: verify
    type Bearer = ();
    type Staff = String;
    type Warehouse = String;

    /// Checks the bearer token of a request: the roles that the token grants, or nobody (401).
    async fn verify_bearer(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<(), ops::BearerScope>>, api::ApiError> {
        // In constant time: the duration of the comparison says nothing about the token.
        let is = |expected: &str| bool::from(token.as_bytes().ct_eq(expected.as_bytes()));
        let scopes = if is(self.token.as_deref().unwrap_or(TOKEN)) {
            vec![ops::BearerScope::Staff]
        } else if is(SERVICE_TOKEN) {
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
    ) -> Result<ops::list_products::Response, api::ApiError> {
        let limit = params.limit.and_then(|n| usize::try_from(n.get()).ok()).unwrap_or(usize::MAX);
        // The cursor is the ID that the page starts at, as text. A client only sends back what it got.
        let start = match params.cursor {
            Some(cursor) => cursor
                .parse()
                .map_err(|_| api::ApiError::new(StatusCode::BAD_REQUEST, &types::Error::new("unknown cursor")))?,
            None => 0,
        };
        let products = self.catalog.products();
        let mut rest = products.by_id.range(start..);
        let body = rest.by_ref().take(limit).map(|(_, product)| product.clone()).collect();
        let x_next = rest.next().map(|(id, _)| id.to_string());
        Ok(ops::list_products::Response::Ok { body, x_next })
    }
    // ANCHOR_END: page

    /// Starts an export and answers before the file is built. The worker that builds it sends `exportReady` to the
    /// `notify` URL with this ID.
    async fn create_export(
        &self,
        _: ops::create_export::Params,
        _: ops::create_export::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::create_export::Response, api::ApiError> {
        let id = self.catalog.next_export.fetch_add(1, Ordering::Relaxed);
        Ok(ops::create_export::Response::Accepted(types::ExportStarted::new(id)))
    }

    // ANCHOR: create-product
    async fn create_product(
        &self,
        params: ops::create_product::Params,
        _: ops::create_product::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::create_product::Response, api::ApiError> {
        let mut products = self.catalog.products();
        let id = products.next_id;
        products.next_id += 1;
        let product = types::Product::from_request(params.body, id);
        products.by_id.insert(id, product.clone());
        drop(products);
        self.catalog.changed(types::ProductEventEvent::Created, product.clone());
        Ok(ops::create_product::Response::Created(product))
    }
    // ANCHOR_END: create-product

    // ANCHOR: get-product
    async fn get_product(
        &self,
        params: ops::get_product::Params,
        _: ops::get_product::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::get_product::Response, api::ApiError> {
        // With the `ETag`, Honig answers `304` itself to a client whose `If-None-Match` names it.
        Ok(match self.catalog.product(params.product_id) {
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
    ) -> Result<ops::delete_product::Response, api::ApiError> {
        let Some(product) = self.catalog.products().by_id.remove(&params.product_id) else {
            return Ok(ops::delete_product::Response::NotFound(types::Error::new("no such product")));
        };
        self.catalog.changed(types::ProductEventEvent::Deleted, product);
        Ok(ops::delete_product::Response::NoContent)
    }

    // ANCHOR: export
    /// The catalog in the media type that the client prefers: JSON, or CSV.
    async fn export_products(
        &self,
        params: ops::export_products::Params,
        _: ops::export_products::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::export_products::Response, api::ApiError> {
        use ops::export_products::{Media, OkBody, Response};
        let products: Vec<types::Product> = self.catalog.products().by_id.values().cloned().collect();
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
    ) -> Result<ops::get_product_photo::Response, api::ApiError> {
        let photos = self.catalog.photos();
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
    ) -> Result<ops::put_product_photo::Response, api::ApiError> {
        let id = params.product_id;
        if self.catalog.product(id).is_none() {
            return Ok(ops::put_product_photo::Response::NotFound);
        }
        // 412 when `If-Match` names another version. `None`: no photo yet, which `If-Match: *` refuses.
        let check = |photos: &BTreeMap<i64, Photo>| {
            ctx.preconditions(photos.get(&id).map(Photo::etag).as_deref().map(honig::CacheValidators::etag))
        };
        // Before a byte of the upload arrives: a stale client sends no photo for nothing.
        check(&self.catalog.photos())?;
        // Every byte in memory, with the media type of the upload. A chunk past `max_body_bytes` is an `Err`: `?`
        // answers `413`.
        let blob = params.body.buffered().await?;
        let mut photos = self.catalog.photos();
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
        _: ops::stream_product_events::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::stream_product_events::Response, api::ApiError> {
        use broadcast::error::RecvError;
        let mut changes = self.catalog.changes.subscribe();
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

    /// A staff token: the scopes that the member of the staff granted it when they signed in.
    async fn verify_staff(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<String, ops::StaffScope>>, api::ApiError> {
        Ok(lock(&self.staff)?.get(&digest(token)).cloned())
    }

    // ANCHOR: verify-cert
    /// The TLS terminator in front verified the certificate. It says so in headers that it sets itself. The subject of
    /// the certificate is who sent the request.
    async fn verify_warehouse(&self, request: &api::Request) -> Result<Option<String>, api::ApiError> {
        let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok());
        let verified = header("x-client-verify") == Some("SUCCESS");
        Ok(header("x-client-subject").filter(|_| verified).map(str::to_owned))
    }
    // ANCHOR_END: verify-cert

    // ANCHOR: receive-items
    /// Stores each line of a JSON Lines body as it arrives. A line that does not parse is an `Err`, and `?` refuses the
    /// request.
    async fn import_products(
        &self,
        mut params: ops::import_products::Params,
        _: ops::import_products::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::import_products::Response, api::ApiError> {
        let mut lines = 0;
        while let Some(line) = params.body.recv().await {
            let line = line?;
            lock(&self.stock)?.insert(line.sku.into_inner(), line.jars.get());
            lines += 1;
        }
        Ok(ops::import_products::Response::Ok(types::Imported::new(lines)))
    }
    // ANCHOR_END: receive-items

    // ANCHOR: receive-form
    /// Every part is decoded before the handler runs: `params.body.title` is the text and `params.body.image` the
    /// bytes with their media type.
    async fn put_label(
        &self,
        params: ops::put_label::Params,
        _: ops::put_label::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::put_label::Response, api::ApiError> {
        let types::PutLabelBody { title, image } = params.body;
        lock(&self.labels)?.insert(params.sku.into_inner(), Label { title, media: image.content_type });
        Ok(ops::put_label::Response::NoContent)
    }
    // ANCHOR_END: receive-form

    async fn report_stock(
        &self,
        params: ops::report_stock::Params,
        _: ops::report_stock::Security<Self>,
        _: &api::Context<'_>,
    ) -> Result<ops::report_stock::Response, api::ApiError> {
        lock(&self.stock)?.insert(params.body.sku.into_inner(), params.body.jars.get());
        Ok(ops::report_stock::Response::NoContent)
    }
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
