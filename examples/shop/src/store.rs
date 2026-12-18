//! What the handlers of both APIs share to read and write the shop's state: locks, digests and expiry.

use sha2::Digest as _;
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use crate::Expiring;
use honig::ApiError;
use honig::jiff::SignedDuration;
use honig::jiff::Timestamp;

/// The value stored under `key` until it ends. An ended one is removed.
pub(crate) fn unexpired<T: Clone>(map: &mut BTreeMap<[u8; 32], Expiring<T>>, key: &[u8; 32]) -> Option<T> {
    if map.get(key).is_some_and(|(_, expires)| *expires <= Timestamp::now()) {
        map.remove(key);
    }
    map.get(key).map(|(value, _)| value.clone())
}

/// The time `seconds` from now.
pub(crate) fn in_seconds(seconds: u32) -> Timestamp {
    Timestamp::now() + SignedDuration::from_secs(seconds.into())
}

/// The SHA-256 of a credential, which is what the shop stores.
pub(crate) fn digest(credential: &str) -> [u8; 32] {
    sha2::Sha256::digest(credential).into()
}

/// The value behind `mutex`, or a `500` when a panic poisoned it.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, ApiError> {
    mutex.lock().map_err(unavailable)
}

/// A `500` that each API's `error_response` sends in its own format. The span of the request records the cause.
pub(crate) fn unavailable(cause: impl std::fmt::Display) -> ApiError {
    ApiError::from(std::io::Error::other(cause.to_string()))
}
