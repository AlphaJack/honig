//! Items decoded from a body as its bytes arrive.

use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use futures_core::Stream;
use serde::de::DeserializeOwned;

use super::super::{Counted, Framing};
use super::Reconnected;
use super::state::State;
use crate::ClientError;
use crate::codec::event_stream::{Fields, sse_boundary, sse_text};
use crate::codec::{sse_item, sse_item_of};
use crate::source::ByteStream;
#[cfg(feature = "base64")]
use crate::text::{DecodeError, DecodeSide};

/// The longest wait that [`backoff`] grows to. A longer `retry` wins.
const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// Failed reconnections that double the wait: 64 times `RETRY` is past [`MAX_BACKOFF`] already.
const MAX_DOUBLINGS: u32 = 6;

/// Returns the wait before a reconnection. It is the `retry` of the stream doubled for each failed reconnection in a
/// row. It stops at a minute or at `retry` if that is longer.
pub(super) fn backoff(retry: Duration, failures: u32) -> Duration {
    retry.saturating_mul(1 << failures.min(MAX_DOUBLINGS)).min(retry.max(MAX_BACKOFF))
}

/// The byte order mark that an SSE stream may start with. It is not part of the first event.
const BOM: &str = "\u{feff}";

/// Decodes the items of a body as its bytes arrive.
pub(crate) struct Decoder<T> {
    pub(super) status: Option<u16>,
    body: ByteStream,
    /// Bytes received; those before `pos` are records already returned.
    buf: Vec<u8>,
    pos: usize,
    /// Where the search for the next record's end resumes: the bytes from `pos` to here contain none.
    scanned: usize,
    done: bool,
    /// Whether the first bytes were seen (an SSE stream may start with a BOM).
    started: bool,
    /// What its framing alone keeps.
    pub(super) state: State,
    /// Reads one record as an item: as `T`, or with the text of its library formats checked first.
    pub(super) item: ReadItem<T>,
    /// The [`Limits`](super::super::Limits) of the sequence and what it has seen: `None` without any.
    pub(super) counted: Option<Box<Counted<T>>>,
    /// The time each pattern match of an item may take: `None` for no limit.
    pub(super) max_pattern_time: Option<Duration>,
    /// The most bytes of one item.
    pub(super) max_item_bytes: usize,
}

/// Reads one record as an item.
type ReadItem<T> = fn(&Record<'_>) -> Result<T, ClientError>;

/// One record of an arriving body and what decoding it needs.
pub(crate) struct Record<'a> {
    status: Option<u16>,
    framing: Framing,
    bytes: &'a [u8],
    /// The text of `bytes` and its fields when they were already parsed: an SSE event's are, to find its `id` and
    /// `retry`.
    event: Option<(&'a str, Fields<'a>)>,
}

impl<'a> Record<'a> {
    /// Returns the record of `bytes`.
    const fn new(status: Option<u16>, framing: Framing, bytes: &'a [u8]) -> Self {
        Self { status, framing, bytes, event: None }
    }
}

/// Returns `record` decoded as `U`: `T`, or `T` decoded through `__private::formats`.
fn decode<U: DeserializeOwned>(record: &Record<'_>) -> Result<U, ClientError> {
    let (status, bytes) = (record.status, record.bytes);
    match record.framing {
        Framing::JsonLines | Framing::JsonSeq => crate::codec::json_record(status, bytes),
        Framing::Sse => match &record.event {
            Some((text, fields)) => sse_item_of(status, text, fields.clone()),
            None => sse_item(status, &sse_text(bytes)),
        },
        #[cfg(feature = "base64")]
        Framing::Multipart => crate::codec::mixed_part_decode(status, bytes),
    }
}

/// Decodes a record as `Validated<T, H>`: the text of each library format in `T` is checked before its library parses
/// it.
pub(super) fn read_validated<T: DeserializeOwned, H: for<'de> crate::formats::Holds<'de, T>>(
    record: &Record<'_>,
) -> Result<T, ClientError> {
    decode::<crate::formats::Validated<T, H>>(record).map(crate::formats::Validated::into_inner)
}

impl<T: DeserializeOwned> Decoder<T> {
    pub(super) fn new(status: Option<u16>, body: ByteStream, state: State) -> Self {
        Self {
            status,
            body,
            buf: vec![],
            pos: 0,
            scanned: 0,
            done: false,
            started: false,
            state,
            item: decode::<T>,
            counted: None,
            max_pattern_time: None,
            max_item_bytes: crate::reject::BODY_LIMIT,
        }
    }

    /// Returns the next item checked against the [`Limits`](super::super::Limits) of the sequence, and the error of an end
    /// short of them.
    pub(super) fn poll_limited(&mut self, cx: &mut Context<'_>) -> Poll<Option<Result<T, ClientError>>> {
        let next = ready!(crate::pattern_time::within(self.max_pattern_time, || self.poll_item(cx)));
        let status = self.status;
        let Some(counted) = self.counted.as_mut() else { return Poll::Ready(next) };
        Poll::Ready(match next {
            Some(Ok(item)) => Some(counted.count(status, item)),
            None => counted.at_end(status).map(Err),
            other @ Some(Err(_)) => other,
        })
    }

    /// Returns the bytes received but not yet returned as items. Also the body still to come.
    pub(crate) fn into_unread(self) -> (Vec<u8>, ByteStream) {
        let Self { mut buf, pos, state, body, .. } = self;
        buf.drain(..pos.min(buf.len()));
        if let State::Lines { frame, at, .. } = state {
            buf.extend_from_slice(frame.get(at..).unwrap_or_default());
        }
        (buf, body)
    }

    /// Returns the next item or `None` once the body has ended.
    fn poll_item(&mut self, cx: &mut Context<'_>) -> Poll<Option<Result<T, ClientError>>> {
        if matches!(self.state, State::Lines { .. }) {
            return self.poll_line(cx);
        }
        loop {
            // A record is decoded where it lies in the buffer. It is never copied out.
            if let Some(at) = self.take_record() {
                if let State::Sse(sse) = &mut self.state {
                    let text = sse_text(self.buf.get(at.clone()).unwrap_or_default());
                    let fields = Fields::of(&text);
                    if let Some(id) = fields.id {
                        id.clone_into(&mut sse.last_event_id);
                    }
                    if let Some(ms) = fields.retry {
                        sse.retry = Duration::from_millis(ms);
                    }
                    if fields.data.is_none() {
                        continue;
                    }
                    let record =
                        Record { event: Some((&text, fields)), ..self.record(self.buf.get(at).unwrap_or_default()) };
                    return Poll::Ready(Some((self.item)(&record)));
                }
                let record = self.buf.get(at).unwrap_or_default();
                if self.skips(record) {
                    continue;
                }
                return Poll::Ready(Some((self.item)(&self.record(record))));
            }
            if self.done && matches!(self.state, State::Sse(_)) {
                // An event the body ended inside is dropped: the stream broke off before it was whole.
                self.pos = self.buf.len();
                self.scanned = self.pos;
                match ready!(self.poll_reconnect(cx)) {
                    None => return Poll::Ready(None),
                    Some(Ok(())) => continue,
                    Some(Err(e)) => return Poll::Ready(Some(Err(e))),
                }
            }
            if self.done {
                self.pos = self.buf.len();
                #[cfg(feature = "base64")]
                if let State::Multipart { needle, closed } = &mut self.state
                    && !std::mem::replace(closed, true)
                {
                    let error = format!("the body does not end with `{}--`", needle.trim_start());
                    return Poll::Ready(Some(Err(self.status.fail(DecodeError::malformed(b"", error)))));
                }
                return Poll::Ready(None);
            }
            match ready!(Pin::new(&mut self.body).poll_next(cx)) {
                Some(Ok(chunk)) => {
                    // Returned records are dropped once they are half the buffer: each byte moves at most once.
                    if self.pos > self.buf.len() / 2 {
                        self.buf.drain(..self.pos);
                        self.scanned -= self.pos;
                        self.pos = 0;
                    }
                    self.buf.extend_from_slice(&chunk);
                    if self.buf.len().saturating_sub(self.pos) > self.max_item_bytes {
                        return Poll::Ready(Some(Err(self.too_large())));
                    }
                }
                // A stream that reconnects resumes after a break as after its end.
                Some(Err(_)) if matches!(&self.state, State::Sse(sse) if sse.resumes()) => self.done = true,
                Some(Err(e)) => return Poll::Ready(Some(Err(e))),
                None => self.done = true,
            }
        }
    }

    /// Sends the request again after the wait. `None` when the stream may not. `Err` when this attempt failed.
    fn poll_reconnect(&mut self, cx: &mut Context<'_>) -> Poll<Option<Result<(), ClientError>>> {
        let State::Sse(sse) = &mut self.state else { return Poll::Ready(None) };
        let resumes = sse.resumes();
        let Some(link) = sse.link.as_mut() else { return Poll::Ready(None) };
        let connecting = match &mut link.connecting {
            Some(connecting) => connecting,
            None if !resumes || sse.max_retries.is_some_and(|max| link.failures >= max) => {
                sse.link = None;
                return Poll::Ready(None);
            }
            None => {
                let wait = crate::transport::sleep(backoff(sse.retry, link.failures));
                let connect = link.again.connect(&sse.last_event_id, self.max_item_bytes);
                link.connecting.insert(Box::pin(async move {
                    wait.await;
                    connect.await
                }))
            }
        };
        let got = ready!(connecting.as_mut().poll(cx));
        link.connecting = None;
        Poll::Ready(match got {
            Reconnected::Open(body) => {
                self.body = body;
                self.buf.clear();
                (self.pos, self.scanned, self.done, self.started, link.failures) = (0, 0, false, false, 0);
                Some(Ok(()))
            }
            Reconnected::Done => {
                sse.link = None;
                None
            }
            Reconnected::Retry(e) => {
                link.failures += 1;
                Some(Err(e))
            }
            Reconnected::Fatal(e) => {
                sse.link = None;
                Some(Err(e))
            }
        })
    }

    /// Returns the next item of a line framing.
    fn poll_line(&mut self, cx: &mut Context<'_>) -> Poll<Option<Result<T, ClientError>>> {
        let State::Lines { framing, frame, at } = &mut self.state else { return Poll::Ready(None) };
        let framing = *framing;
        // A line carries no item when it is blank.
        let read = |item: ReadItem<T>, status, bytes: &[u8]| {
            (!crate::codec::blank_record(bytes)).then(|| item(&Record::new(status, framing, bytes)))
        };
        loop {
            let rest = frame.get(*at..).unwrap_or_default();
            // JSON Lines ends a record at a line break; `json-seq` at the RS that starts the next one (RFC 7464), so a
            // record may span lines.
            let separator = if framing == Framing::JsonSeq { crate::codec::RECORD_SEPARATOR } else { b'\n' };
            if let Some(end) = memchr::memchr(separator, rest) {
                let line = *at..*at + end;
                *at += end + 1;
                if !self.buf.is_empty() {
                    self.buf.extend_from_slice(frame.get(line.clone()).unwrap_or_default());
                }
                let record =
                    if self.buf.is_empty() { frame.get(line).unwrap_or_default() } else { self.buf.as_slice() };
                let item = read(self.item, self.status, record);
                self.buf.clear();
                match item {
                    Some(item) => return Poll::Ready(Some(item)),
                    None => continue,
                }
            }
            self.buf.extend_from_slice(rest);
            *at = frame.len();
            if self.buf.len() > self.max_item_bytes {
                return Poll::Ready(Some(Err(self.too_large())));
            }
            if self.done {
                let item = read(self.item, self.status, &self.buf);
                self.buf.clear();
                return Poll::Ready(item);
            }
            match ready!(Pin::new(&mut self.body).poll_next(cx)) {
                Some(Ok(next)) => (*frame, *at) = (next, 0),
                Some(Err(e)) => return Poll::Ready(Some(Err(e))),
                None => self.done = true,
            }
        }
    }

    /// Ends the stream after an item longer than `max_item_bytes`, without a reconnection.
    fn too_large(&mut self) -> ClientError {
        if let State::Sse(sse) = &mut self.state {
            sse.link = None;
        }
        self.buf.clear();
        (self.pos, self.scanned, self.done) = (0, 0, true);
        ClientError::TooLarge(self.max_item_bytes)
    }

    /// Returns a record that carries no item. Only a multipart part gets here: lines and events are read before.
    #[cfg_attr(not(feature = "base64"), expect(clippy::unused_self, reason = "no multipart part gets here"))]
    fn skips(&self, record: &[u8]) -> bool {
        #[cfg(feature = "base64")]
        if let State::Multipart { closed, .. } = self.state {
            // After the closing delimiter is the epilogue. It carries no part.
            return closed && record.is_empty();
        }
        crate::codec::blank_record(record)
    }

    /// Returns where the next complete SSE event or multipart part lies in the buffer if it contains one. It counts as
    /// consumed.
    fn take_record(&mut self) -> Option<std::ops::Range<usize>> {
        #[cfg(feature = "base64")]
        if matches!(self.state, State::Multipart { .. }) {
            return self.take_part();
        }
        if matches!(self.state, State::Sse(_)) && !self.started {
            // The BOM may arrive a byte at a time: decide once it could be whole.
            if self.buf.len() < BOM.len() && !self.done {
                return None;
            }
            self.started = true;
            if self.buf.starts_with(BOM.as_bytes()) {
                self.pos = BOM.len();
                self.scanned = self.pos;
            }
        }
        let pending = self.buf.get(self.pos..)?;
        let from = self.scanned - self.pos;
        let (end, consumed) = match sse_boundary(pending, from, self.done) {
            Ok(found) => found,
            Err(stopped) => {
                self.scanned = self.pos + stopped;
                return None;
            }
        };
        let record = self.pos..self.pos + end;
        self.pos += consumed;
        self.scanned = self.pos;
        Some(record)
    }

    /// Returns the record at `bytes` with what decoding it needs.
    fn record<'a>(&'a self, bytes: &'a [u8]) -> Record<'a> {
        Record::new(self.status, self.state.framing(), bytes)
    }

    /// Returns the next whole part with its headers and body between two delimiter lines. The preamble before the first
    /// delimiter and the epilogue after the closing one are skipped.
    #[cfg(feature = "base64")]
    fn take_part(&mut self) -> Option<std::ops::Range<usize>> {
        let State::Multipart { needle, closed } = &self.state else { return None };
        if *closed {
            self.pos = self.buf.len();
            self.scanned = self.pos;
            return None;
        }
        let needle = needle.as_bytes();
        let pending = self.buf.get(self.pos..)?;
        if !self.started {
            // The first delimiter line. It is at the start or after the preamble.
            let delimiter = needle.get(2..)?;
            let at = find(pending, delimiter)?;
            // A body without parts starts with its closing delimiter.
            if pending.get(at + delimiter.len()..)?.starts_with(b"--") {
                if let State::Multipart { closed, .. } = &mut self.state {
                    *closed = true;
                }
                return self.take_part();
            }
            let eol = find(&pending[at..], b"\n")?;
            self.pos += at + eol + 1;
            self.started = true;
            self.scanned = self.pos;
            return self.take_part();
        }
        // Search the bytes that came since the last miss only, and the end of the ones before that a delimiter may
        // start in.
        let from = self.scanned.max(self.pos) - self.pos;
        let Some(next) = pending.get(from..).and_then(|p| find(p, needle)).map(|at| from + at) else {
            self.scanned = (self.buf.len() + 1).saturating_sub(needle.len()).max(self.pos);
            return None;
        };
        let after = next + needle.len();
        let rest = pending.get(after..)?;
        // `--` closes the body. Otherwise the line break that ends the delimiter line opens the next part: until it
        // arrives, the part waits.
        let record = self.pos..self.pos + next;
        if rest.starts_with(b"--") {
            if let State::Multipart { closed, .. } = &mut self.state {
                *closed = true;
            }
            self.pos = self.buf.len();
        } else {
            let eol = find(rest, b"\n")?;
            self.pos += after + eol + 1;
        }
        self.scanned = self.pos;
        Some(record)
    }
}

/// Returns where `needle` first starts in `hay`.
#[cfg(feature = "base64")]
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    memchr::memmem::find(hay, needle)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Fields, Framing, Record, backoff, decode};

    /// An SSE event decodes from the fields that `poll_item` already parsed for its `id` and `retry`: its bytes are
    /// not decoded or parsed again.
    #[test]
    fn an_event_decodes_from_its_parsed_fields() {
        let text = "data: 2\n";
        let record = Record { event: Some((text, Fields::of(text))), ..Record::new(None, Framing::Sse, b"data: 1\n") };
        assert_eq!(decode::<u32>(&record).unwrap(), 2);
    }

    /// `poll_item` hands an event to the reader with the fields that it parsed.
    #[test]
    fn an_event_reaches_the_reader_with_its_fields() {
        let body = futures_util::stream::iter([Ok(bytes::Bytes::from_static(b"id: 1\ndata: 2\n\n"))]);
        let mut decoder =
            super::Decoder::<bool>::new(None, super::ByteStream::chunks(body, None), super::State::of(Framing::Sse));
        decoder.item = |record| Ok(record.event.is_some());
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(matches!(decoder.poll_item(&mut cx), std::task::Poll::Ready(Some(Ok(true)))));
    }

    /// Events that arrive one per frame keep the buffer to a few events, and each one decodes whole.
    #[test]
    fn the_buffer_drops_the_events_already_returned() {
        let frames: Vec<_> = (100..400).map(|n| Ok(bytes::Bytes::from(format!("data: {n}\n\n")))).collect();
        let body = super::ByteStream::chunks(futures_util::stream::iter(frames), None);
        let mut decoder = super::Decoder::<u32>::new(None, body, super::State::of(Framing::Sse));
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        for n in 100..400 {
            assert!(matches!(decoder.poll_item(&mut cx), std::task::Poll::Ready(Some(Ok(m))) if m == n));
            assert!(decoder.buf.len() <= 3 * "data: 100\n\n".len(), "{} bytes after {n}", decoder.buf.len());
        }
    }

    #[test]
    fn the_wait_doubles_up_to_a_minute_or_the_retry() {
        let s = Duration::from_secs;
        let waits: Vec<Duration> = (0..8).map(|f| backoff(s(1), f)).collect();
        assert_eq!(waits, [s(1), s(2), s(4), s(8), s(16), s(32), s(60), s(60)]);
        assert_eq!(backoff(s(90), 3), s(90), "a longer retry is the cap");
    }
}
