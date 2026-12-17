//! Callbacks: a partner asks the shop for an export and gets `exportReady` at a URL of its own when the file is built.

use honig::ReqwestTransport;
use shop::Shop;
use shop::api::internal::{self as api, operations as ops, types};
use shop::webhooks::{receiver_key, sender, signed, verify};
use std::sync::Arc;
use subtle::ConstantTimeEq as _;

/// The server of the partner. It prints each export that the shop announces, so it never polls for one.
struct Inbox;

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
        let ready = req.params.body;
        println!("partner receives:           export {} is ready at {}", ready.id, ready.download);
        Ok(ops::export_ready::Response::NoContent)
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The partner serves the callback at a path of its choice. It got its key from the shop when it signed up. A layer
    // verifies the signature over the body under that key, so a changed body or a replayed request gets `401`.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let notify = format!("http://{}/hooks/exports", listener.local_addr()?);
    let key = receiver_key(&notify)?;
    let inbox = api::webhooks::serve(Arc::new(Inbox), api::webhooks::Webhook::ExportReady)
        .operation_layer(tower::filter::AsyncFilterLayer::new(move |req| verify(key, req)))
        .into_service();
    tokio::spawn(async move { axum::serve(listener, axum::Router::new().fallback_service(inbox)).await });

    // The partner asks for an export. The shop answers before the file exists.
    let shop = api::Client::new("", api::Server::new(Shop::default()).into_service())?.with_bearer(shop::TOKEN);
    let params = ops::create_export::Params::builder().notify(notify.as_str()).build()?;
    let started = shop.create_export(params.clone()).await?.into_result()?;
    println!("shop answers:               export {} started", started.id);

    // The URL of the callback comes from the request that declares it: its `notify` parameter.
    let url = ops::create_export::callbacks::export_ready_url(&params).ok_or("the request has no notify URL")?;
    // `sender` refuses a URL that is not `https` or reaches a private address, as the partner's here does.
    let refused =
        [("send to the partner's URL:", url.as_str()), ("send to a private address:", "https://10.0.0.7/hooks")];
    for (label, refused) in refused {
        if let Err(error) = sender(refused).await {
            println!("{label:<27} refused: {error}");
        }
    }

    // This program sends to the loopback address anyway, signed and over plain HTTP.
    let download = format!("https://shop.example.com/exports/{}.csv", started.id);
    let ready = types::ExportReady::builder().id(started.id).download(download).build()?;
    let callback = signed(ReqwestTransport::new(), receiver_key(&url)?).with_bearer("from-the-shop");
    callback.export_ready(&url, ready.clone()).await?;

    // Signed with the key of another receiver, the partner refuses the callback.
    let elsewhere = receiver_key("https://partner.example.org/hooks")?;
    let misdirected = signed(ReqwestTransport::new(), elsewhere).with_bearer("from-the-shop");
    if let Err(api::ClientError::UnexpectedStatus { status, .. }) = misdirected.export_ready(&url, ready.clone()).await
    {
        println!("callback for another key:   {status}");
    }

    // Without the signature, the partner refuses the callback.
    let unsigned = api::WebhookClient::new(ReqwestTransport::new()).with_bearer("from-the-shop");
    let refused = unsigned.export_ready(&url, ready).await;
    if let Err(api::ClientError::UnexpectedStatus { status, .. }) = refused {
        println!("callback without signature: {status}");
    }
    Ok(())
}
