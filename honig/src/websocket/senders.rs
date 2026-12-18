//! The senders of open connections by a key of the application.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use super::Sender;

/// The senders of open connections by a key of the application, such as the account that opened each.
///
/// A connection of a key replaces the one before it. An entry goes once its connection closes, so the application
/// needs no cleanup when a connection ends, and a connection that closes after a newer one of its key replaced it
/// takes nothing away. The entries of closed connections go at the next [`Senders::insert`] or lookup of their key.
pub struct Senders<K, S> {
    open: Mutex<BTreeMap<K, S>>,
}

/// What a [`Senders`] keeps: the sender of a channel, which a generated server hands to its handshake method.
#[doc(hidden)]
pub trait ChannelSender: Clone {
    /// Returns the sender of the socket.
    fn socket_sender(&self) -> &Sender;
}

impl ChannelSender for Sender {
    fn socket_sender(&self) -> &Sender {
        self
    }
}

impl<K: Ord, S: ChannelSender> Senders<K, S> {
    /// Returns an empty set of senders.
    #[must_use]
    pub const fn new() -> Self {
        Self { open: Mutex::new(BTreeMap::new()) }
    }

    /// Keeps `sender` for `key`, in place of the sender before it.
    pub fn insert(&self, key: K, sender: S) {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        open.retain(|_, kept| !kept.socket_sender().is_closed());
        open.insert(key, sender);
    }

    /// Returns the sender of the open connection of `key`, or `None` when it has none.
    #[must_use]
    pub fn get(&self, key: &K) -> Option<S> {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let closed = open.get(key)?.socket_sender().is_closed();
        if closed {
            open.remove(key);
            return None;
        }
        open.get(key).cloned()
    }
}

impl<K: Ord, S: ChannelSender> Default for Senders<K, S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K, S> fmt::Debug for Senders<K, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Senders").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The open connection of one warehouse stays when a connection of another warehouse comes.
    #[test]
    fn an_open_connection_stays_when_another_key_connects() {
        let senders = Senders::new();
        let (berlin, _berlin_frames) = super::super::socket::queue();
        let (hamburg, _hamburg_frames) = super::super::socket::queue();
        senders.insert("berlin", Sender::new(berlin, false));
        senders.insert("hamburg", Sender::new(hamburg, false));
        assert!(senders.get(&"berlin").is_some());
    }
}
