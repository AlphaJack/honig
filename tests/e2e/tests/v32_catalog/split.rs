//! A large server split into modules: the `impl` forwards each operation to a function of its part of the API.

use honig::http::StatusCode;
use honig::http::request::Parts;
use std::collections::BTreeMap;

use super::{api, ops, types};

/// The catalog, whose handlers live in modules by part of the API.
#[derive(Default)]
struct Split {
    products: BTreeMap<i64, types::Product>,
}

/// The handlers of the products. Each takes the server and what the request carries.
mod products {
    use super::{Split, ops, types};

    pub(super) fn get(catalog: &Split, params: &ops::get_product::Params) -> ops::get_product::Response {
        match catalog.products.get(&params.product_id) {
            Some(product) => ops::get_product::Response::Ok(product.clone()),
            None => ops::get_product::Response::NotFound(types::Error::new("no such product")),
        }
    }
}

impl api::Api for Split {
    // One line per operation: the trait stays one `impl`, and each part of the API has a file of its own.
    async fn get_product(
        &self,
        req: ops::get_product::Request<Self>,
    ) -> Result<ops::get_product::Response, api::ApiError> {
        Ok(products::get(self, &req.params))
    }

    type Bearer = ();

    type CatalogSocket = super::shared::NoLiveCatalog;

    async fn catalog_socket(
        &self,
        _: &Parts,
        (): ops::catalog_socket::Security<Self>,
    ) -> Result<super::shared::NoLiveCatalog, api::ApiError> {
        super::shared::no_live_catalog()
    }

    fn error_response(rejection: &api::RejectedRequest) -> types::Error {
        super::shared::error_body(rejection)
    }

    async fn verify_bearer(
        &self,
        _: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<(), ops::BearerScope>>, api::ApiError> {
        Ok(Some(().into()))
    }

    not_here!(
        list_products,
        create_product,
        export_products,
        create_export,
        delete_product,
        get_product_photo,
        put_product_photo;
        stream_product_events
    );
    no_back_office!();
}

/// A request reaches the handler in its module.
#[tokio::test]
async fn an_operation_reaches_its_module() {
    let service = api::Server::new(Split::default()).into_service();
    let client = api::Client::new("", service).unwrap().with_bearer("any");
    let answer = client.get_product(ops::get_product::Params::new(7)).await.unwrap();
    assert!(matches!(answer, ops::get_product::Response::NotFound(_)), "{answer:?}");
}
