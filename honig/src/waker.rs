//! The waker a pending future keeps to be woken again.

use std::task::{Context, Waker};

/// Stores `cx`'s waker in `slot` unless it is there already. Returns whether it stored one.
pub(crate) fn register(slot: &mut Option<Waker>, cx: &Context<'_>) -> bool {
    let stale = !slot.as_ref().is_some_and(|w| w.will_wake(cx.waker()));
    if stale {
        *slot = Some(cx.waker().clone());
    }
    stale
}
