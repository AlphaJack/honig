//! Reconnecting an event stream through the transport of the client as the WHATWG `EventSource` does.

use serde::de::DeserializeOwned;

use std::sync::Arc;

use crate::stream::{Reconnect, Reconnected};
use crate::{
    Body, BoxFuture, ClientError, ItemStream, Request, Response, Transport, message::Message, stream::Connecting,
};

/// Decodes an answer to a reconnection that is not the stream: the error that ends the stream, `None` for a declared
/// success that is no stream.
type Declared = Arc<dyn Fn(Response) -> BoxFuture<'static, Option<ClientError>> + Send + Sync>;

/// Sends `req` again through `transport` and expects the `status` of the stream. `declared` decodes any other answer.
struct Resend<Tr> {
    transport: Tr,
    req: Request,
    status: Option<u16>,
    declared: Declared,
}

impl<Tr: Transport> Reconnect for Resend<Tr> {
    fn connect(&mut self, last_event_id: &str, limit: usize) -> Connecting {
        let mut req = crate::message::copy_request(&self.req);
        let headers = req.headers_mut();
        headers.insert(http::header::ACCEPT, http::HeaderValue::from_static("text/event-stream"));
        headers.insert(http::header::CACHE_CONTROL, http::HeaderValue::from_static("no-cache"));
        headers.remove("last-event-id");
        let id = (!last_event_id.is_empty()).then(|| http::HeaderValue::from_str(last_event_id));
        let (transport, status, declared) = (self.transport.clone(), self.status, Arc::clone(&self.declared));
        Box::pin(async move {
            match id {
                Some(Ok(id)) => {
                    req.headers_mut().insert("last-event-id", id);
                }
                Some(Err(e)) => return Reconnected::Fatal(ClientError::Encode(format!("Last-Event-ID: {e}"))),
                None => {}
            }
            let resp = match crate::client::transport::send_streaming(&transport, req).await {
                Ok(resp) => resp,
                Err(e) => return Reconnected::Retry(e),
            };
            let s = resp.status().as_u16();
            let media =
                crate::media::check_response_media(resp.status(), resp.content_type(), None, &["text/event-stream"]);
            match (s, media) {
                (s, _) if s == http::StatusCode::NO_CONTENT => Reconnected::Done,
                (s, Ok(())) if Some(s) == status => Reconnected::Open(resp.into_body().into_stream()),
                (s, Err(e)) if Some(s) == status => Reconnected::Fatal(e),
                (s, _) => {
                    let (head, body) = resp.into_parts();
                    let body = match body.collect_within(limit).await {
                        Ok(body) => body,
                        Err(e) => return Reconnected::Fatal(e),
                    };
                    let busy = s == http::StatusCode::TOO_MANY_REQUESTS
                        || http::StatusCode::from_u16(s).is_ok_and(|s| s.is_server_error());
                    if busy {
                        return Reconnected::Retry(ClientError::UnexpectedStatus {
                            status: head.status,
                            headers: head.headers,
                            body,
                        });
                    }
                    let declared = declared(Response::from_parts(head, Body::new(body))).await;
                    declared.map_or(Reconnected::Done, Reconnected::Fatal)
                }
            }
        })
    }
}

impl<T: DeserializeOwned> ItemStream<T> {
    /// Reconnects the stream when it ends or breaks off, as the `EventSource` of a browser does.
    ///
    /// The stream keeps a clone of the transport. Wrap a transport that is not `Clone` in an `Arc`.
    ///
    /// 1. The stream waits for [`ItemStream::retry`]: the `retry` of the server, or 3 seconds until the server sends
    ///    one.
    /// 2. It sends the same request again with `Last-Event-ID`. The server resumes after the last event that arrived
    ///    whole.
    /// 3. It discards an event that the connection broke inside. The server sends that event again. So no event is
    ///    lost or received twice.
    ///
    /// A failed reconnection is an `Err`, and the next poll tries again. Each wait is twice as long as the one before,
    /// up to a minute. A `429` or `5xx` counts as failed.
    ///
    /// The stream ends in these cases:
    ///
    /// - The server answers `204` or another status. `declared` decodes that answer as the operation's response: a
    ///   declared error ends the stream with its typed `ClientError::ErrorResponse`, a declared success with no error.
    /// - The response is not `text/event-stream`.
    /// - [`ItemStream::max_retries`] reconnections failed in a row.
    /// - [`ItemStream::no_reconnect`] was called. The stream then ends with its body.
    ///
    /// Only an event stream reconnects. A stream of another framing ends where its body ends. So does a stream
    /// without a request to send again: a streamed request body cannot be sent twice.
    ///
    /// A request whose method is not idempotent, such as `POST`, is sent again only after the server sent an event
    /// `id`: the server then resumes the stream and does not run the operation again (RFC 9110 9.2.2). Without an `id`
    /// the stream ends where its body ends, and a break is an `Err`.
    #[must_use]
    #[doc(hidden)]
    pub fn reconnecting<Tr: Transport>(
        self,
        transport: Tr,
        req: Option<Request>,
        declared: impl Fn(Response) -> BoxFuture<'static, Option<ClientError>> + Send + Sync + 'static,
    ) -> Self {
        let Some(req) = req else { return self };
        let status = self.status().map(|s| s.as_u16());
        let id = req.header("Last-Event-ID").map(std::borrow::Cow::into_owned);
        let idempotent = req.method().is_idempotent();
        let declared: Declared = Arc::new(declared);
        self.set_reconnect(Box::new(Resend { transport, req, status, declared }), id.as_deref(), idempotent);
        self
    }
}
