//! The waker a pending future keeps to be woken again.

use std::task::{Context, Waker};

/// Stores `cx`'s waker in `slot` unless it is there already. Returns whether it stored one.
pub(crate) fn register(slot: &mut Option<Waker>, cx: &Context<'_>) -> bool {
    let stale = !slot.as_ref().is_some_and(|w| wakes(w, cx));
    if stale {
        *slot = Some(cx.waker().clone());
    }
    stale
}

/// Adds `cx`'s waker to `wakers` unless it is there already.
#[cfg(all(feature = "websockets", feature = "client"))]
pub(crate) fn register_among(wakers: &mut Vec<Waker>, cx: &Context<'_>) {
    if !wakers.iter().any(|w| wakes(w, cx)) {
        wakers.push(cx.waker().clone());
    }
}

/// Returns whether `waker` wakes the task of `cx`.
fn wakes(waker: &Waker, cx: &Context<'_>) -> bool {
    waker.will_wake(cx.waker())
}
