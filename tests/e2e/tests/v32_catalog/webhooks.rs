//! The callback of the catalog: the shop sends `exportReady` and the server of a partner receives it.

use honig::ReqwestTransport;
use honig::http::StatusCode;
use shop::webhooks::{Key, receiver_key, sender, signed, verify};
use std::sync::{Arc, Mutex};
use subtle::ConstantTimeEq as _;

use super::{api, ops, types};

/// Tells `url` that the export `ready.id` is built. `url` is the `notify` parameter of the `createExport` request.
async fn notify(sender: &api::WebhookClient, url: &str, ready: types::ExportReady) -> Result<(), api::ClientError> {
    sender.export_ready(url, ops::export_ready::Params::new(ready)).await?;
    Ok(())
}

/// The server of a partner. It keeps each export that the shop announces, so it never polls for one.
#[derive(Default)]
struct Inbox {
    exports: Mutex<Vec<types::ExportReady>>,
}

impl api::webhooks::Api for Inbox {
    type Bearer = ();

    fn error_response(rejection: api::webhooks::RejectedRequest) -> api::Response {
        rejection.json(&types::Error::new(rejection.message()))
    }

    /// The shop signs in with the key that the partner gave it.
    async fn verify_bearer(
        &self,
        key: &str,
        _: &api::Request,
    ) -> Result<Option<api::Granted<(), ops::BearerScope>>, api::ApiError> {
        let valid = bool::from(key.as_bytes().ct_eq(b"from-the-shop"));
        Ok(valid.then(|| ().into()))
    }

    async fn export_ready(
        &self,
        req: ops::export_ready::Request<Self>,
    ) -> Result<ops::export_ready::Response, api::ApiError> {
        // A handler that panicked while it held the lock left the inbox half written: `500`, not a panic.
        let mut exports = self.exports.lock().map_err(|_poisoned| {
            api::ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, &types::Error::new("the inbox lock is poisoned"))
        })?;
        exports.push(req.params.body);
        Ok(ops::export_ready::Response::NoContent)
    }
}

/// Serves the callback at whatever URL the router is mounted on, verified under `key`.
fn inbox(inbox: Arc<Inbox>, key: Key) -> axum::Router {
    let service = (api::webhooks::serve(inbox, api::webhooks::Webhook::ExportReady))
        .operation_layer(tower::filter::AsyncFilterLayer::new(move |req| verify(key, req)))
        .into_service();
    axum::Router::new().fallback_service(service)
}

/// Serves `received` on the loopback address under the key of its URL, and returns that URL.
async fn listen(received: Arc<Inbox>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hooks/exports", listener.local_addr().unwrap());
    let app = inbox(received, receiver_key(&url).unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    url
}

/// The export 7, built at a URL of the shop.
fn ready() -> types::ExportReady {
    types::builders::ExportReady { id: 7, download: "https://shop.example.com/exports/7.csv" }.build().unwrap()
}

#[tokio::test]
async fn the_callback_reaches_the_inbox_of_the_partner() {
    let received = Arc::new(Inbox::default());
    let url = listen(Arc::clone(&received)).await;
    // The inbox listens on the loopback address, which `sender` refuses: the test signs over a plain transport.
    let key = receiver_key(&url).unwrap();
    let sender = signed(ReqwestTransport::new(), key).with_bearer("from-the-shop");
    notify(&sender, &url, ready()).await.unwrap();
    assert_eq!(*received.exports.lock().unwrap(), [ready()]);
    let unsigned = api::WebhookClient::new(ReqwestTransport::new()).with_bearer("from-the-shop");
    let refused = notify(&unsigned, &url, ready()).await;
    assert!(matches!(refused, Err(api::ClientError::UnexpectedStatus { status, .. }) if status == 401), "{refused:?}");
    let unknown_sender = signed(ReqwestTransport::new(), key);
    let refused = notify(&unknown_sender.with_bearer("guess"), &url, ready()).await;
    assert!(matches!(refused, Err(api::ClientError::UnexpectedStatus { status, .. }) if status == 401), "{refused:?}");
}

/// A callback signed under the key of another receiver is refused: each receiver checks its own key.
#[tokio::test]
async fn a_callback_for_another_receiver_is_refused() {
    let received = Arc::new(Inbox::default());
    let url = listen(Arc::clone(&received)).await;
    let other = receiver_key(&url.replace("127.0.0.1", "localhost")).unwrap();
    assert_ne!(other, receiver_key(&url).unwrap());
    let misdirected = signed(ReqwestTransport::new(), other).with_bearer("from-the-shop");
    let refused = notify(&misdirected, &url, ready()).await;
    assert!(matches!(refused, Err(api::ClientError::UnexpectedStatus { status, .. }) if status == 401), "{refused:?}");
    assert!(received.exports.lock().unwrap().is_empty());
}

/// A callback URL that is not `https` or reaches the network of the shop gets no client.
#[tokio::test]
async fn a_private_callback_url_is_refused() {
    for url in [
        "http://partner.example.com/hooks",
        "https://127.0.0.1/hooks",
        "https://169.254.169.254/latest/meta-data",
        "https://10.0.0.7/hooks",
        "https://[::1]/hooks",
        "https://[::ffff:192.168.1.1]/hooks",
    ] {
        assert!(sender(url).await.is_err(), "{url}");
    }
    assert!(sender("https://93.184.215.14/hooks").await.is_ok());
}

/// A panic while the inbox was locked turns the next callback into the `500` of the handler, not a second panic.
#[tokio::test]
async fn a_poisoned_inbox_answers_500() {
    let received = Arc::new(Inbox::default());
    let held = Arc::clone(&received);
    std::thread::spawn(move || {
        let _exports = held.exports.lock();
        panic!("a handler panicked while it held the lock");
    })
    .join()
    .unwrap_err();
    let url = listen(received).await;
    let sender = signed(ReqwestTransport::new(), receiver_key(&url).unwrap()).with_bearer("from-the-shop");
    let answer = notify(&sender, &url, ready()).await;
    let Err(api::ClientError::UnexpectedStatus { status, body, .. }) = answer else { panic!("{answer:?}") };
    assert_eq!(status, 500);
    assert!(String::from_utf8_lossy(&body).contains("the inbox lock is poisoned"), "the handler answered, not a panic");
}
