//! What an item stream keeps for its framing alone.

use super::super::Framing;
use super::{Connecting, RETRY, Reconnect};

/// What a [`Decoder`](super::Decoder) keeps for its framing alone.
pub(super) enum State {
    /// JSON Lines and `json-seq`: the frame being parsed and where in it the next record starts. Its records are
    /// decoded where they lie. Only a record that spans two frames is joined in `buf`. `buf` then contains only that
    /// record.
    Lines {
        framing: Framing,
        frame: bytes::Bytes,
        at: usize,
    },
    Sse(Box<SseState>),
    /// What ends each part, `\r\n--` and the boundary of the `Content-Type` of the response, and whether the closing
    /// delimiter came.
    #[cfg(feature = "base64")]
    Multipart {
        needle: String,
        closed: bool,
    },
}

/// What an event stream keeps to reconnect.
pub(super) struct SseState {
    /// The last `id` parsed and the wait before a reconnection. A reconnection sends the `id` as `Last-Event-ID`.
    pub(super) last_event_id: String,
    pub(super) retry: std::time::Duration,
    /// How the stream reconnects when it ends or breaks off; `None` once it may not.
    pub(super) link: Option<Link>,
    /// How many reconnections in a row may fail.
    pub(super) max_retries: Option<u32>,
}

/// How an event stream reconnects.
pub(super) struct Link {
    /// Sends the request again.
    pub(super) again: Box<dyn Reconnect>,
    /// The reconnection under way: its wait and then its request.
    pub(super) connecting: Option<Connecting>,
    /// Failed reconnections in a row.
    pub(super) failures: u32,
    /// Whether the method of the request is idempotent. Only then is it sent again without a `Last-Event-ID`.
    pub(super) idempotent: bool,
}

impl SseState {
    /// Returns whether the stream sends its request again when it ends or breaks off: an idempotent request always,
    /// another one only to resume after an event `id`.
    pub(super) fn resumes(&self) -> bool {
        self.link.as_ref().is_some_and(|link| link.idempotent || !self.last_event_id.is_empty())
    }
}

impl State {
    /// Returns the state of a body with `framing`. A multipart body has no boundary yet.
    pub(super) fn of(framing: Framing) -> Self {
        match framing {
            Framing::JsonLines | Framing::JsonSeq => Self::Lines { framing, frame: bytes::Bytes::new(), at: 0 },
            Framing::Sse => Self::Sse(Box::new(SseState {
                last_event_id: String::new(),
                retry: RETRY,
                link: None,
                max_retries: None,
            })),
            #[cfg(feature = "base64")]
            Framing::Multipart => Self::Multipart { needle: String::new(), closed: false },
        }
    }

    /// Returns what an event stream keeps to reconnect. `None` for any other framing.
    pub(super) fn sse(&mut self) -> Option<&mut SseState> {
        match self {
            Self::Sse(sse) => Some(sse),
            Self::Lines { .. } => None,
            #[cfg(feature = "base64")]
            Self::Multipart { .. } => None,
        }
    }

    pub(super) const fn framing(&self) -> Framing {
        match self {
            Self::Lines { framing, .. } => *framing,
            Self::Sse(_) => Framing::Sse,
            #[cfg(feature = "base64")]
            Self::Multipart { .. } => Framing::Multipart,
        }
    }
}
