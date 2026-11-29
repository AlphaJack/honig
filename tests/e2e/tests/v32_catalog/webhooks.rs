//! The callback of the catalog: the shop sends `productCreated` and the server of a partner receives it.

use honig::http::StatusCode;
use std::sync::{Arc, Mutex};
use subtle::ConstantTimeEq as _;

use super::{api, honey, ops, types};

// ANCHOR: send
/// Tells `url` about a new product. `url` is the `notify` parameter of the `createProduct` request.
async fn notify(
    sender: &api::WebhookClient<impl api::Transport>,
    url: &str,
    product: types::ProductRequest,
) -> Result<(), api::ClientError> {
    let params = ops::create_product_product_created::Params::new(product);
    sender.create_product_product_created(url, params).await?;
    Ok(())
}
// ANCHOR_END: send

// ANCHOR: receive
/// The server of a partner. It keeps each product that the shop announces.
#[derive(Default)]
struct Inbox {
    products: Mutex<Vec<types::ProductRequest>>,
}

impl api::Webhooks for Inbox {
    type ApiKey = ();

    fn error_response(rejection: api::WebhookRejection) -> api::Response {
        rejection.json(&types::Error::new(rejection.message()))
    }

    /// The shop signs in with the key that the partner gave it.
    async fn verify_api_key(
        &self,
        key: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<(), ops::ApiKeyScope>>, api::ApiError> {
        let valid = bool::from(key.as_bytes().ct_eq(b"from-the-shop"));
        Ok(valid.then(|| api::Granted { value: (), scopes: vec![] }))
    }

    async fn create_product_product_created(
        &self,
        params: ops::create_product_product_created::Params,
        _: ops::create_product_product_created::Security<Self>,
        _: &api::WebhookContext<'_>,
    ) -> ops::create_product_product_created::Result {
        // A handler that panicked while it held the lock left the inbox half written: `500`, not a panic.
        let mut products = self
            .products
            .lock()
            .map_err(|_| api::ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "the inbox lock is poisoned"))?;
        products.push(params.body);
        Ok(ops::create_product_product_created::Response::NoContent)
    }
}

/// Serves the callback at whatever URL the router is mounted on.
fn inbox(inbox: Arc<Inbox>) -> axum::Router {
    axum::Router::new().fallback_service(api::webhook(inbox, api::Webhook::CreateProductProductCreated).into_service())
}
// ANCHOR_END: receive

#[tokio::test]
async fn the_callback_reaches_the_inbox_of_the_partner() {
    let received = Arc::new(Inbox::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hooks/products", listener.local_addr().unwrap());
    let app = inbox(Arc::clone(&received));
    tokio::spawn(async move { axum::serve(listener, app).await });
    let transport = honig::ReqwestTransport::new("http://unused.invalid").unwrap();
    let sender = api::WebhookClient::new(transport).with_api_key("from-the-shop");
    notify(&sender, &url, honey()).await.unwrap();
    assert_eq!(*received.products.lock().unwrap(), [honey()]);
    let stranger = api::WebhookClient::new(honig::ReqwestTransport::new("http://unused.invalid").unwrap());
    let refused = notify(&stranger.with_api_key("guess"), &url, honey()).await;
    assert!(matches!(refused, Err(api::ClientError::UnexpectedStatus { status, .. }) if status == 401), "{refused:?}");
}

/// A panic while the inbox was locked turns the next callback into the `500` of the handler, not a second panic.
#[tokio::test]
async fn a_poisoned_inbox_answers_500() {
    let received = Arc::new(Inbox::default());
    let held = Arc::clone(&received);
    std::thread::spawn(move || {
        let _products = held.products.lock();
        panic!("a handler panicked while it held the lock");
    })
    .join()
    .unwrap_err();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hooks/products", listener.local_addr().unwrap());
    let app = inbox(received);
    tokio::spawn(async move { axum::serve(listener, app).await });
    let transport = honig::ReqwestTransport::new("http://unused.invalid").unwrap();
    let sender = api::WebhookClient::new(transport).with_api_key("from-the-shop");
    let answer = notify(&sender, &url, honey()).await;
    let Err(api::ClientError::UnexpectedStatus { status, body }) = answer else { panic!("{answer:?}") };
    assert_eq!(status, 500);
    assert!(String::from_utf8_lossy(&body).contains("the inbox lock is poisoned"), "the handler answered, not a panic");
}
