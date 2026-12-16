//! The internal API: the products, their photos and their stock, for the services and the staff tools of the shop.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use honig::http::request::Parts;
use honig::websocket::CloseFrame;
use subtle::ConstantTimeEq as _;
use tokio::sync::broadcast;

use crate::api::internal::{self as api, operations as ops, types};
use crate::store::{digest, lock, unexpired};
use crate::{Label, Shop, TOKEN};

// ANCHOR: catalog
/// The products, their photos and their stock, in memory.
pub(crate) struct Catalog {
    /// Shared with each connection to the live catalog.
    products: Arc<Mutex<Products>>,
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
            products: Arc::default(),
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
        self.changes.send(types::ProductEvent::new(event, product)).ok();
    }
}

impl api::Api for Shop {
    type Staff = String;
    type Warehouse = String;
    // ANCHOR: verify
    type Bearer = ();

    /// Checks the bearer token of a request: the roles that the token grants, or nobody (401).
    async fn verify_bearer(
        &self,
        token: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<(), ops::BearerScope>>, api::ApiError> {
        // Constant time comparison
        let is_token = |known: &str| bool::from(token.as_bytes().ct_eq(known.as_bytes()));
        let staff = self.token.as_deref().unwrap_or(TOKEN);
        let service = self.service_token.as_deref();
        let scopes = if is_token(staff) {
            vec![ops::BearerScope::Staff]
        } else if service.is_some_and(is_token) {
            vec![]
        } else {
            return Ok(None);
        };
        Ok(Some(api::Granted::new((), scopes)))
    }
    // ANCHOR_END: verify

    // ANCHOR: error_response
    /// A request that the server refuses itself (no route, input that does not decode, a handler `Err`) in the shop's `Error`: the
    /// detail goes in `message`.
    fn error_response(rejection: &api::RejectedRequest) -> types::Error {
        types::Error::new(rejection.message())
    }
    // ANCHOR_END: error_response

    // ANCHOR: page
    /// One page of the catalog: at most `limit` products from the cursor on, and the cursor of the next page.
    async fn list_products(
        &self,
        req: ops::list_products::Request<Self>,
    ) -> Result<ops::list_products::Response, api::ApiError> {
        let limit = usize::from(req.params.limit);
        // The cursor is the ID that the page starts at, as text. A client only sends back what it got.
        let start = match req.params.cursor.map(|cursor| cursor.parse()) {
            Some(Ok(id)) => id,
            Some(Err(_not_an_id)) => {
                let refused = types::Error::new("unknown cursor");
                let status = ops::list_products::DefaultStatus::BAD_REQUEST;
                return Ok(ops::list_products::Response::default(status, refused));
            }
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
        _: ops::create_export::Request<Self>,
    ) -> Result<ops::create_export::Response, api::ApiError> {
        let id = self.catalog.next_export.fetch_add(1, Ordering::Relaxed);
        Ok(ops::create_export::Response::Accepted(types::ExportStarted::new(id)))
    }

    // ANCHOR: create-product
    async fn create_product(
        &self,
        req: ops::create_product::Request<Self>,
    ) -> Result<ops::create_product::Response, api::ApiError> {
        let mut products = self.catalog.products();
        let id = products.next_id;
        products.next_id += 1;
        let product = types::Product::from_request(req.params.body, id);
        products.by_id.insert(id, product.clone());
        drop(products);
        self.catalog.changed(types::ProductEventEvent::Created, product.clone());
        Ok(ops::create_product::Response::Created(product))
    }
    // ANCHOR_END: create-product

    // ANCHOR: get-product
    async fn get_product(
        &self,
        req: ops::get_product::Request<Self>,
    ) -> Result<ops::get_product::Response, api::ApiError> {
        Ok(match self.catalog.product(req.params.product_id) {
            Some(product) => ops::get_product::Response::Ok(product),
            None => ops::get_product::Response::NotFound(types::Error::new("no such product")),
        })
    }
    // ANCHOR_END: get-product

    async fn delete_product(
        &self,
        req: ops::delete_product::Request<Self>,
    ) -> Result<ops::delete_product::Response, api::ApiError> {
        let Some(product) = self.catalog.products().by_id.remove(&req.params.product_id) else {
            return Ok(ops::delete_product::Response::NotFound(types::Error::new("no such product")));
        };
        self.catalog.changed(types::ProductEventEvent::Deleted, product);
        Ok(ops::delete_product::Response::NoContent)
    }

    // ANCHOR: export
    /// The catalog in the media type that the client prefers: JSON, or CSV.
    async fn export_products(
        &self,
        req: ops::export_products::Request<Self>,
    ) -> Result<ops::export_products::Response, api::ApiError> {
        use ops::export_products::{Media, OkBody, Response};
        let products: Vec<types::Product> = self.catalog.products().by_id.values().cloned().collect();
        let body = match req.params.media {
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
        req: ops::get_product_photo::Request<Self>,
    ) -> Result<ops::get_product_photo::Response, api::ApiError> {
        let photos = self.catalog.photos();
        let Some(photo) = photos.get(&req.params.product_id) else {
            return Ok(ops::get_product_photo::Response::NotFound);
        };
        // With the `ETag`, Honig answers `304` itself to a client whose `If-None-Match` names it.
        Ok(ops::get_product_photo::Response::Ok { body: photo.blob.clone(), etag: Some(photo.etag()) })
    }
    // ANCHOR_END: download

    // ANCHOR: upload
    /// Stores a new version of the photo. A client that sends `If-Match` replaces only the version it read.
    async fn put_product_photo(
        &self,
        req: ops::put_product_photo::Request<Self>,
    ) -> Result<ops::put_product_photo::Response, api::ApiError> {
        let id = req.params.product_id;
        if self.catalog.product(id).is_none() {
            return Ok(ops::put_product_photo::Response::NotFound);
        }
        // 412 when `If-Match` names another version. `None`: no photo yet, which `If-Match: *` refuses.
        let check = |photos: &BTreeMap<i64, Photo>| {
            req.context.preconditions(photos.get(&id).map(Photo::etag).as_deref().map(honig::CacheValidators::etag))
        };
        // Before a byte of the upload arrives: a stale client sends no photo for nothing.
        check(&self.catalog.photos())?;
        // Every byte in memory, with the media type of the upload. A chunk past `max_body_bytes` is an `Err`: `?`
        // answers `413`.
        let blob = req.params.body.buffered().await?;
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
    /// reconnected. The body ends when the shop stops or the client falls behind, and its loop ends when the client
    /// leaves.
    async fn stream_product_events(
        &self,
        _: ops::stream_product_events::Request<Self>,
    ) -> Result<ops::stream_product_events::Response, api::ApiError> {
        use broadcast::error::RecvError;
        let mut changes = self.catalog.changes.subscribe();
        Ok(ops::stream_product_events::Response::Ok(api::Items::produce(|out| async move {
            loop {
                match changes.recv().await {
                    Ok(event) => out.send(event).await,
                    // This client was too slow and missed changes. The body ends, so it reconnects and reads the
                    // catalog again instead of going on with a gap.
                    Err(RecvError::Lagged(_) | RecvError::Closed) => return,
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
        Ok(unexpired(&mut *lock(&self.staff)?, &digest(token)))
    }

    // ANCHOR: verify-cert
    /// The TLS terminator in front verified the certificate. It says so in headers that it sets itself, beside the
    /// secret that only it and the shop know, so a client cannot vouch for itself. The subject of the certificate is
    /// who sent the request.
    async fn verify_warehouse(&self, request: &api::Request) -> Result<Option<String>, api::ApiError> {
        let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok());
        let (Some(secret), Some(sent)) = (self.proxy_secret.as_deref(), header("x-proxy-secret")) else {
            return Ok(None);
        };
        // In constant time: how long the comparison takes does not tell how much of the secret matched.
        let from_proxy = bool::from(sent.as_bytes().ct_eq(secret.as_bytes()));
        if !from_proxy || header("x-client-verify") != Some("SUCCESS") {
            return Ok(None);
        }
        Ok(header("x-client-subject").map(str::to_owned))
    }
    // ANCHOR_END: verify-cert

    // ANCHOR: receive-items
    /// Stores each line of a JSON Lines body as it arrives. A line that does not parse is an `Err`, and `?` refuses the
    /// request.
    async fn import_products(
        &self,
        mut req: ops::import_products::Request<Self>,
    ) -> Result<ops::import_products::Response, api::ApiError> {
        let mut lines = 0;
        while let Some(line) = req.params.body.recv().await {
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
    async fn put_label(&self, req: ops::put_label::Request<Self>) -> Result<ops::put_label::Response, api::ApiError> {
        let types::PutLabelBody { title, image } = req.params.body;
        lock(&self.labels)?.insert(req.params.sku.into_inner(), Label { title, media: image.media });
        Ok(ops::put_label::Response::NoContent)
    }
    // ANCHOR_END: receive-form

    async fn report_stock(
        &self,
        req: ops::report_stock::Request<Self>,
    ) -> Result<ops::report_stock::Response, api::ApiError> {
        lock(&self.stock)?.insert(req.params.body.sku.into_inner(), req.params.body.jars.get());
        Ok(ops::report_stock::Response::NoContent)
    }

    // ANCHOR: socket
    type CatalogSocket = Watcher;

    /// `verify_bearer` checked the token of the handshake: a service or a member of the staff opened it.
    async fn catalog_socket(
        &self,
        _: &Parts,
        (): ops::catalog_socket::Security<Self>,
    ) -> Result<Watcher, api::ApiError> {
        let changes = Some(self.catalog.changes.subscribe());
        Ok(Watcher { products: Arc::clone(&self.catalog.products), changes })
    }
    // ANCHOR_END: socket
}

// ANCHOR: watcher
/// One connection to the live catalog: it answers lookups and pushes each change.
pub struct Watcher {
    products: Arc<Mutex<Products>>,
    /// The changes since the handshake, until `open` takes them.
    changes: Option<broadcast::Receiver<types::ProductEvent>>,
}

impl std::fmt::Debug for Watcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watcher").finish_non_exhaustive()
    }
}

impl api::server::CatalogSocket for Watcher {
    /// Pushes each change in a task of its own, until the client leaves or falls behind.
    async fn open(&mut self, mut sender: api::server::CatalogSender) -> Result<(), CloseFrame> {
        let Some(mut changes) = self.changes.take() else { return Ok(()) };
        tokio::spawn(async move {
            while let Ok(event) = changes.recv().await {
                if sender.send(event).await.is_err() {
                    return;
                }
            }
        });
        Ok(())
    }

    async fn look_up_product(&mut self, lookup: types::Lookup) -> Result<types::Found, CloseFrame> {
        let products = self.products.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(types::Found { product: products.by_id.get(&lookup.id).cloned(), ..types::Found::new(lookup.id) })
    }
}
// ANCHOR_END: watcher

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
