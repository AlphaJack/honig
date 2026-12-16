//! A client function tested against a stub server: a typed `Api` that returns the answers the test needs, in memory.

use honig::http::StatusCode;
use honig::http::request::Parts;

use super::{api, ops, types};

/// The code under test: the name of a product, or `None` when the catalog has no such product.
async fn product_name(client: &api::Client, id: i64) -> Result<Option<String>, api::ClientError> {
    Ok(match client.get_product(ops::get_product::Params::new(id)).await? {
        ops::get_product::Response::Ok(types::Product::Jar(jar)) => Some(jar.name),
        ops::get_product::Response::Ok(types::Product::Course(course)) => Some(course.name),
        ops::get_product::Response::NotFound(_) => None,
    })
}

// ANCHOR: stub
/// A catalog with one jar, 7. The compiler checks each answer against the description, as it does for the real server.
struct SingleJar;

impl api::Api for SingleJar {
    async fn get_product(
        &self,
        req: ops::get_product::Request<Self>,
    ) -> Result<ops::get_product::Response, api::ApiError> {
        Ok(match req.params.product_id {
            7 => ops::get_product::Response::Ok(types::Jar::new(7, "Acacia honey").into()),
            _ => ops::get_product::Response::NotFound(types::Error::new("no such product")),
        })
    }

    // The other methods of `Api`: the bearer check, the error body and the operations that this test never calls.
    // ANCHOR_END: stub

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
    // ANCHOR: stub-end
}
// ANCHOR_END: stub-end

// ANCHOR: stub-test
#[tokio::test]
async fn the_name_of_a_product_comes_from_the_catalog() {
    let service = api::Server::new(SingleJar).into_service();
    let client = api::Client::new("", service).unwrap().with_bearer("any");
    assert_eq!(product_name(&client, 7).await.unwrap().as_deref(), Some("Acacia honey"));
    assert_eq!(product_name(&client, 8).await.unwrap(), None);
}
// ANCHOR_END: stub-test
