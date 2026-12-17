//! The waker a pending future leaves for the task that polled it.

use std::task::{Context, Waker};

/// Stores `cx`'s waker in `slot` unless it is there already. Returns whether it stored it.
pub(crate) fn register(slot: &mut Option<Waker>, cx: &Context<'_>) -> bool {
    if slot.as_ref().is_some_and(|w| w.will_wake(cx.waker())) {
        return false;
    }
    *slot = Some(cx.waker().clone());
    true
}
