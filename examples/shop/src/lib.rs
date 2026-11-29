//! The catalog of a shop: the module that `cargo honig generate` writes from `openapi.yaml` and the handlers of its
//! operations.

pub mod api;
/// A client for the book supplier: a second module from `supplier.yaml`.
pub mod shipping;

use honig::http::StatusCode;
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};
use subtle::ConstantTimeEq as _;

use api::{operations as ops, types};

/// The API key of the staff when the shop is given no other: see [`Catalog::with_api_key`].
pub const API_KEY: &str = "secret";
/// The API key of a partner.
pub const PARTNER_KEY: &str = "partner";

// ANCHOR: role
/// Who a valid key belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Changes the catalog.
    Staff,
    /// Only looks at the catalog.
    Partner,
}
// ANCHOR_END: role

// ANCHOR: catalog
/// The catalog in memory. The ID of a product is its index. A deleted product leaves its place empty.
#[derive(Default)]
pub struct Catalog {
    api_key: Option<String>,
    products: Mutex<Vec<Option<types::Product>>>,
    photos: Mutex<BTreeMap<i64, Photo>>,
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

/// The value of `mutex`, or a `500` when a handler panicked while it held it.
fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, api::ApiError> {
    mutex.lock().map_err(|_| api::ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "catalog lock poisoned"))
}

impl Catalog {
    /// Sets the API key of the staff. Without it the key is [`API_KEY`].
    #[must_use]
    pub fn with_api_key(mut self, key: String) -> Self {
        self.api_key = Some(key);
        self
    }

    /// How many products the catalog has.
    pub fn count(&self) -> Result<usize, api::ApiError> {
        Ok(self.products()?.iter().flatten().count())
    }

    fn products(&self) -> Result<MutexGuard<'_, Vec<Option<types::Product>>>, api::ApiError> {
        lock(&self.products)
    }

    /// The product with this ID. `None` when it was deleted or never added.
    fn product(&self, id: i64) -> Result<Option<types::Product>, api::ApiError> {
        let products = self.products()?;
        Ok(usize::try_from(id).ok().and_then(|i| products.get(i)?.clone()))
    }
}

impl api::Api for Catalog {
    // ANCHOR: verify
    type ApiKey = Role;

    /// Checks the `X-API-Key` of a request: who the key belongs to, or nobody (401).
    async fn verify_api_key(&self, key: &str, _: &api::Request) -> Result<Option<Role>, api::ApiError> {
        // In constant time: the duration of the comparison says nothing about the key.
        let is = |expected: &str| bool::from(key.as_bytes().ct_eq(expected.as_bytes()));
        Ok(if is(self.api_key.as_deref().unwrap_or(API_KEY)) {
            Some(Role::Staff)
        } else {
            is(PARTNER_KEY).then_some(Role::Partner)
        })
    }
    // ANCHOR_END: verify

    // ANCHOR: error_response
    /// A request that the server refuses itself (no route, bad input, a handler `Err`) in the shop's `Error`: the
    /// detail goes in `message`.
    fn error_response(rejection: api::Rejection) -> api::Response {
        rejection.json(&types::Error::new(rejection.message()))
    }
    // ANCHOR_END: error_response

    async fn list_products(
        &self,
        params: ops::list_products::Params,
        _: ops::list_products::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::list_products::Result {
        let limit = params.limit.and_then(|n| usize::try_from(n.get()).ok()).unwrap_or(usize::MAX);
        let body = self.products()?.iter().flatten().take(limit).cloned().collect();
        Ok(ops::list_products::Response::Ok { body, x_next: None })
    }

    // ANCHOR: create-product
    async fn create_product(
        &self,
        params: ops::create_product::Params,
        security: ops::create_product::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::create_product::Result {
        let ops::create_product::Security::ApiKey(role) = security;
        if role != Role::Staff {
            let error = types::Error::new("only staff members can add products".to_owned());
            return Ok(ops::create_product::Response::Forbidden(error));
        }
        let mut products = self.products()?;
        let id = i64::try_from(products.len()).unwrap_or(i64::MAX);
        let product = match params.body {
            types::ProductRequest::Jar(jar) => {
                types::Product::Jar(types::Jar { id, kind: jar.kind, name: jar.name, raw: jar.raw, sku: jar.sku })
            }
            types::ProductRequest::Course(course) => {
                types::Product::Course(types::Course { id, kind: course.kind, name: course.name, seats: course.seats })
            }
        };
        products.push(Some(product.clone()));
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
        Ok(match self.product(params.product_id)? {
            Some(product) => ops::get_product::Response::Ok(product),
            None => ops::get_product::Response::NotFound(types::Error::new("no such product".to_owned())),
        })
    }
    // ANCHOR_END: get-product

    async fn delete_product(
        &self,
        params: ops::delete_product::Params,
        _: ops::delete_product::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::delete_product::Result {
        let mut products = self.products()?;
        let gone = usize::try_from(params.product_id).ok().and_then(|i| products.get_mut(i)?.take());
        Ok(match gone {
            Some(_) => ops::delete_product::Response::NoContent,
            None => ops::delete_product::Response::NotFound(types::Error::new("no such product".to_owned())),
        })
    }

    // ANCHOR: export
    /// The catalog in the media type that the client prefers: JSON, or CSV with the kind and the name of each product.
    async fn export_products(
        &self,
        params: ops::export_products::Params,
        _: ops::export_products::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::export_products::Result {
        let products: Vec<types::Product> = self.products()?.iter().flatten().cloned().collect();
        let body = match params.media {
            ops::export_products::Media::Json => ops::export_products::OkBody::Json(products),
            ops::export_products::Media::Csv => {
                let row = |kind: &str, name: &str| format!("{kind},\"{}\"\n", name.replace('"', "\"\""));
                let rows = products.iter().map(|product| match product {
                    types::Product::Jar(jar) => row("jar", &jar.name),
                    types::Product::Course(course) => row("course", &course.name),
                });
                ops::export_products::OkBody::Csv(std::iter::once("kind,name\n".to_owned()).chain(rows).collect())
            }
        };
        Ok(ops::export_products::Response::Ok(body))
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
        let photos = lock(&self.photos)?;
        let Some(photo) = photos.get(&params.product_id) else {
            return Ok(ops::get_product_photo::Response::NotFound);
        };
        Ok(ops::get_product_photo::Response::Ok { body: photo.blob.clone(), e_tag: Some(photo.etag()) })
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
        if self.product(params.product_id)?.is_none() {
            return Ok(ops::put_product_photo::Response::NotFound);
        }
        // Every byte in memory, with the media type of the upload. A chunk past `max_body_bytes` is an `Err`: `?`
        // answers `413`.
        let blob = params.body.buffered().await?;
        let mut photos = lock(&self.photos)?;
        let current = photos.get(&params.product_id);
        let (version, etag) = (current.map_or(1, |p| p.version + 1), current.map(Photo::etag));
        // 412 when `If-Match` names another version. `None`: no photo yet, which `If-Match: *` refuses.
        ctx.preconditions(etag.as_deref().map(honig::CacheValidators::etag))?;
        photos.insert(params.product_id, Photo { blob, version });
        Ok(ops::put_product_photo::Response::NoContent)
    }
    // ANCHOR_END: upload

    /// The shop keeps no history of its changes: the feed has ended.
    async fn stream_product_events(
        &self,
        _: ops::stream_product_events::Params,
        _: ops::stream_product_events::Security<Self>,
        _: &api::Context<'_>,
    ) -> ops::stream_product_events::Result {
        Ok(ops::stream_product_events::Response::NoContent)
    }
}
