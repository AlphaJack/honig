//! Opens the WebSocket of a generated client: the handshake goes through the client's transport with its credentials.

use std::fmt;
use std::sync::Arc;

use super::session::{Connect, Session};
use super::{RefusedError, Socket};
use crate::ClientError;
use crate::auth::Requirement;
use crate::client::auth::{Credentials, apply_auth, resolve_auth};
use crate::client::transport::BoxTransport;
use crate::transport::BoxFuture;

/// Signs a request of a handshake.
type Sign = Box<dyn Fn(crate::Request) -> BoxFuture<'static, Result<crate::Request, ClientError>> + Send + Sync>;

/// The request of each handshake of a [`Session`]: its URI and headers, and the credentials of the socket's `security`
/// when it has one. A token source gives them afresh for each handshake, also when the socket opens again.
#[doc(hidden)]
pub struct Signer {
    uri: http::Uri,
    headers: http::HeaderMap,
    sign: Option<Sign>,
}

impl fmt::Debug for Signer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let signs = self.sign.is_some();
        f.debug_struct("Signer").field("uri", &self.uri).field("headers", &self.headers).field("signs", &signs).finish()
    }
}

impl Signer {
    /// Returns the signer of a socket that asks for no credentials: each handshake has the URI and headers of
    /// `request`.
    #[must_use]
    pub fn unsigned(request: crate::Request) -> Self {
        let (http::request::Parts { uri, headers, .. }, _) = request.into_parts();
        Self { uri, headers, sign: None }
    }

    /// Returns the signer of a socket whose `security` is `requirements`: each handshake has the URI and headers of
    /// `request`, and a token source of `credentials` gives the credentials of `operation`, the handshake of the socket.
    #[must_use]
    pub fn signed<Op: Copy + Send + Sync + 'static>(
        request: crate::Request,
        credentials: Credentials<Op>,
        requirements: &'static [&'static [Requirement]],
        with: &'static [(&'static str, &'static str)],
        operation: Op,
    ) -> Self {
        let credentials = Arc::new(credentials);
        let sign: Sign = Box::new(move |mut request| {
            let credentials = Arc::clone(&credentials);
            Box::pin(async move {
                let resolved = resolve_auth(&credentials, requirements, with, operation).await?;
                apply_auth(&mut request, &resolved, requirements, with)?;
                Ok(request)
            })
        });
        Self { sign: Some(sign), ..Self::unsigned(request) }
    }

    /// Returns the request of the next handshake.
    async fn request(&self) -> Result<crate::Request, ClientError> {
        let mut request = crate::Request::default();
        *request.uri_mut() = self.uri.clone();
        *request.headers_mut() = self.headers.clone();
        match &self.sign {
            Some(sign) => sign(request).await,
            None => Ok(request),
        }
    }
}

/// Opens a socket to `uri` through `transport` over HTTP/1.1: the request body carries the frames this end sends and the
/// response body brings the peer's. A transport that upgrades the connection after `101` puts its bytes there.
async fn open(transport: &BoxTransport, signer: &Signer, max_message: usize) -> Result<Socket, ClientError> {
    let (http::request::Parts { uri, headers, .. }, _) = signer.request().await?.into_parts();
    let (mut req, mut opening) = super::open(uri, http::Version::HTTP_11).map_err(ClientError::transport)?;
    req.headers_mut().extend(headers);
    if let Some(frames) = opening.frames() {
        *req.body_mut() = frames;
    }
    let resp = crate::client::transport::send_streaming(transport, req).await?;
    let (head, body) = resp.into_parts();
    // Clones share the stream: the body of a refused handshake is still there to read.
    let inbound = body.into_stream();
    match opening.finish(&head, inbound.clone(), max_message) {
        Ok((socket, _)) => Ok(socket),
        Err(RefusedError::Status(status)) => {
            let body = crate::Body::from(inbound).collect_within(max_message).await?;
            Err(ClientError::UnexpectedStatus { status, headers: head.headers, body })
        }
        Err(e @ RefusedError::Accept) => Err(ClientError::transport(e)),
    }
}

/// Opens the socket of a [`Session`] again: `signer` signs each handshake.
struct Connector {
    transport: BoxTransport,
    signer: Arc<Signer>,
    max_message: usize,
}

impl Connect for Connector {
    fn uri(&self) -> &http::Uri {
        &self.signer.uri
    }

    fn connect(&self) -> BoxFuture<'static, Result<Socket, ClientError>> {
        let (transport, signer, max_message) = (self.transport.clone(), Arc::clone(&self.signer), self.max_message);
        Box::pin(async move { open(&transport, &signer, max_message).await })
    }
}

impl Session {
    /// Opens a socket through `transport` with the handshake of `signer`, which signs each reconnect again. Each
    /// pattern match of a decode takes at most the `max_pattern_time` in force here.
    ///
    /// # Errors
    /// The transport failed or the server did not accept the WebSocket.
    #[doc(hidden)]
    pub async fn open(transport: BoxTransport, signer: Signer, max_message: usize) -> Result<Self, ClientError> {
        let socket = open(&transport, &signer, max_message).await?;
        let connector = Connector { transport, signer: Arc::new(signer), max_message };
        Ok(Self::new(socket, Arc::new(connector), max_message))
    }
}
