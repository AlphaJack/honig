//! Callbacks: a partner asks the shop for an export and gets `exportReady` at a URL of its own when the file is built.

use honig::ReqwestTransport;
use shop::Shop;
use shop::api::internal::{self as api, operations as ops, types};
use shop::webhooks::{sender, signed, verify};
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
        req: ops::export_ready::HandlerRequest<Self>,
    ) -> Result<ops::export_ready::Response, api::ApiError> {
        let ready = req.params.body;
        println!("partner receives:           export {} is ready at {}", ready.id, ready.download);
        Ok(ops::export_ready::Response::NoContent)
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The partner serves the callback at a path of its choice. A layer verifies the signature over the body, so a
    // changed body or a replayed request gets `401`.
    let inbox = api::webhooks::serve(Arc::new(Inbox), api::webhooks::Webhook::ExportReady)
        .operation_layer(tower::filter::AsyncFilterLayer::new(verify))
        .into_service();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let notify = format!("http://{}/hooks/exports", listener.local_addr()?);
    tokio::spawn(axum::serve(listener, axum::Router::new().fallback_service(inbox)).into_future());

    // The partner asks for an export. The shop answers before the file exists.
    let shop = api::Client::new("", api::Server::new(Shop::default()).into_service())?.with_bearer(shop::TOKEN);
    let params = ops::create_export::Params::builder().notify(notify.as_str()).build()?;
    let ops::create_export::Response::Accepted(started) = shop.create_export(params.clone()).await?;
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
    let download = format!("https://shop.example.com/exports/{}.csv", started.id).parse()?;
    let ready = types::ExportReady { id: started.id, download };
    let callback = signed(ReqwestTransport::new()).with_bearer("from-the-shop");
    callback.export_ready(&url, ops::export_ready::Params::new(ready.clone())).await?;

    // Without the signature, the partner refuses the callback.
    let unsigned = api::WebhookClient::new(ReqwestTransport::new()).with_bearer("from-the-shop");
    let refused = unsigned.export_ready(&url, ops::export_ready::Params::new(ready)).await;
    if let Err(api::ClientError::UnexpectedStatus { status, .. }) = refused {
        println!("callback without signature: {status}");
    }
    Ok(())
}
