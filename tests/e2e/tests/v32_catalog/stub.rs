//! A client function tested against a stub server: a typed `Api` that returns the answers the test needs, in memory.

use honig::http::StatusCode;

use super::{api, ops, types};

/// The code under test: the name of a product, or `None` when the catalog has no such product.
async fn product_name(client: &api::Client, id: i64) -> Result<Option<String>, api::ClientError> {
    Ok(match client.get_product(ops::get_product::Params::new(id)).await? {
        ops::get_product::Response::Ok { body: types::Product::Jar(jar), .. } => Some(jar.name),
        ops::get_product::Response::Ok { body: types::Product::Course(course), .. } => Some(course.name),
        _ => None,
    })
}

// ANCHOR: stub
/// A catalog with one jar, 7. The compiler checks each answer against the description, as it does for the real server.
struct SingleJar;

impl api::Api for SingleJar {
    async fn get_product(
        &self,
        params: ops::get_product::Params,
        _: ops::get_product::Security<Self>,
        _: &api::Context,
    ) -> Result<ops::get_product::Response, api::ApiError> {
        Ok(match params.product_id {
            7 => ops::get_product::Response::Ok { body: types::Jar::new(7, "Acacia honey").into(), etag: None },
            _ => ops::get_product::Response::NotFound(types::Error::new("no such product")),
        })
    }
    // ANCHOR_END: stub

    type Bearer = ();

    fn error_response(rejection: api::Rejection) -> api::Response {
        super::error_body(rejection)
    }

    async fn verify_bearer(
        &self,
        _: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<(), ops::BearerScope>>, api::ApiError> {
        Ok(Some(api::Granted { value: (), scopes: vec![] }))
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

// ANCHOR: stub-test
#[tokio::test]
async fn the_name_of_a_product_comes_from_the_catalog() {
    let service = api::Server::new(SingleJar).into_service();
    let client = api::Client::new("", service).unwrap().with_bearer("any");
    assert_eq!(product_name(&client, 7).await.unwrap().as_deref(), Some("Acacia honey"));
    assert_eq!(product_name(&client, 8).await.unwrap(), None);
}
// ANCHOR_END: stub-test
