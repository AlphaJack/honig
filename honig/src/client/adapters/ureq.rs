//! Blocking `ureq` transport. It is included when the crate depends on `ureq`.

use std::io::Read;

use ureq::{RequestExt, http};

use crate::{Body, ByteStream, ClientError, Request, Response, source::BodySource};

/// The most bytes that one pull of a streamed response returns. A pull returns what has arrived up to this.
const CHUNK: usize = 16 << 10;

/// Blocking `ureq` transport: `api::Client::new("https://api.example.com", api::UreqTransport::new())?`,
/// then `api::block_on(client.some_operation(params))`. Each call blocks its thread.
///
/// TLS comes from your own `ureq` dependency: honig turns off its default features, so cargo adds the ones that your
/// crate turns on. With none of `rustls` or `native-tls` every `https` request fails.
#[derive(Debug, Clone)]
pub struct UreqTransport {
    /// The underlying agent. Configure timeouts, proxies, TLS and middleware on it. Error statuses come back as
    /// responses whatever it says about them.
    agent: ureq::Agent,
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqTransport {
    /// Creates a transport with a default agent that follows no redirect: a `3xx` is the answer, as the description
    /// declares it, and a request never reaches an address that its caller did not name. To follow redirects, pass an
    /// agent that does to [`with_agent`](Self::with_agent).
    #[must_use]
    pub fn new() -> Self {
        Self::with_agent(ureq::Agent::new_with_config(ureq::Agent::config_builder().max_redirects(0).build()))
    }

    /// Creates a transport with your own agent.
    #[must_use]
    pub const fn with_agent(agent: ureq::Agent) -> Self {
        Self { agent }
    }

    /// Runs `req` on the agent. Error statuses come back as responses. So documented error bodies decode.
    fn run(&self, req: http::Request<impl ureq::AsSendBody>) -> Result<http::Response<ureq::Body>, ureq::Error> {
        req.with_agent(&self.agent).configure().http_status_as_error(false).run()
    }

    /// Sends `req` and returns once the head of the response has arrived. Its body is still to come.
    fn start(&self, req: Request) -> Result<http::Response<ureq::Body>, ClientError> {
        let (mut head, body) = req.into_parts();
        let (bytes, stream) = body.into_parts();
        // A streamed body goes out as it is produced. It is chunked or has its length when its source knows it.
        match stream.take_source() {
            None => self.run(http::Request::from_parts(head, &bytes[..])),
            Some(source) => {
                if let Some(len) = source.size() {
                    head.headers
                        .insert(http::header::CONTENT_LENGTH, http::HeaderValue::from(bytes.len() as u64 + len));
                }
                let mut pieces = Pieces { buf: bytes, pos: 0, rest: Some(source) };
                self.run(http::Request::from_parts(head, ureq::SendBody::from_reader(&mut pieces)))
            }
        }
        .map_err(ClientError::transport)
    }
}

impl tower_service::Service<Request> for UreqTransport {
    type Response = Response;
    type Error = ClientError;
    type Future = std::future::Ready<Result<Response, ClientError>>;

    fn poll_ready(&mut self, _: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), ClientError>> {
        std::task::Poll::Ready(Ok(()))
    }

    /// Blocks until the head has arrived. Each chunk of the body is what has arrived by the time that it is asked
    /// for. So an event stream yields each event as the server sends it.
    fn call(&mut self, req: Request) -> Self::Future {
        std::future::ready(self.start(req).map(|resp| {
            resp.map(|body| {
                let reader = body.into_with_config().limit(u64::MAX).reader();
                Body::stream(ByteStream::chunks(futures_util::stream::iter(DecoderInput(reader, vec![0; CHUNK])), None))
            })
        }))
    }
}

/// A response body received as it arrives, read through one reused buffer. Each pull blocks this thread until some bytes
/// come. Every `ureq` call does this. A piece keeps only the bytes it carries.
struct DecoderInput<R>(R, Vec<u8>);

impl<R: Read> Iterator for DecoderInput<R> {
    type Item = Result<bytes::Bytes, ClientError>;

    fn next(&mut self) -> Option<Self::Item> {
        let read = loop {
            match self.0.read(&mut self.1) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                other => break other,
            }
        };
        match read {
            Ok(0) => None,
            Ok(n) => Some(Ok(bytes::Bytes::copy_from_slice(self.1.get(..n).unwrap_or_default()))),
            Err(e) => Some(Err(ClientError::transport(e))),
        }
    }
}

/// A streamed upload as `Read`. First the bytes in memory and then each piece. This thread waits for each piece.
struct Pieces {
    buf: bytes::Bytes,
    pos: usize,
    rest: Option<std::pin::Pin<Box<dyn BodySource>>>,
}

impl Read for Pieces {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.pos == self.buf.len() {
            let Some(source) = self.rest.as_mut() else { return Ok(0) };
            match crate::block_on(crate::source::next_piece(source)) {
                Some(Ok(piece)) => (self.buf, self.pos) = (piece, 0),
                None => {
                    self.rest = None;
                    return Ok(0);
                }
                Some(Err(e)) => {
                    self.rest = None;
                    return Err(std::io::Error::other(e.to_string()));
                }
            }
        }
        let left = self.buf.get(self.pos..).unwrap_or_default();
        let n = left.len().min(out.len());
        out.get_mut(..n).unwrap_or_default().copy_from_slice(left.get(..n).unwrap_or_default());
        self.pos += n;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    /// A short read keeps only its bytes, not the whole read buffer.
    #[test]
    fn a_piece_keeps_only_its_bytes() {
        let mut incoming = super::DecoderInput(&b"data: 1\n\n"[..], vec![0; super::CHUNK]);
        let piece = incoming.next().unwrap().unwrap();
        assert_eq!(piece, &b"data: 1\n\n"[..]);
        assert_eq!(piece.try_into_mut().unwrap().capacity(), 9);
        assert!(incoming.next().is_none());
    }

    /// A reader that fails once with `kind`, then gives `data`.
    struct Fails(Option<std::io::ErrorKind>, &'static [u8]);

    impl std::io::Read for Fails {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if let Some(kind) = self.0.take() {
                return Err(kind.into());
            }
            std::io::Read::read(&mut self.1, buf)
        }
    }

    /// An interrupted read is read again. Any other error ends the body.
    #[test]
    fn only_an_interrupted_read_is_read_again() {
        let first = |kind| super::DecoderInput(Fails(Some(kind), b"x"), vec![0; 8]).next().unwrap();
        assert_eq!(first(std::io::ErrorKind::Interrupted).unwrap(), &b"x"[..]);
        assert!(first(std::io::ErrorKind::Other).is_err());
    }
}
