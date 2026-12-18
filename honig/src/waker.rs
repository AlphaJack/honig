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
#[cfg(all(feature = "websocket", feature = "client"))]
pub(crate) fn register_among(wakers: &mut Vec<Waker>, cx: &Context<'_>) {
    if !wakers.iter().any(|w| wakes(w, cx)) {
        wakers.push(cx.waker().clone());
    }
}

/// Returns whether `waker` wakes the task of `cx`.
fn wakes(waker: &Waker, cx: &Context<'_>) -> bool {
    waker.will_wake(cx.waker())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Wake, Waker};

    /// A task that counts how often it was woken.
    #[derive(Default)]
    struct Task(AtomicUsize);

    impl Wake for Task {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The waker of the task that polls last is the one kept, and it is kept once.
    #[test]
    fn the_waker_of_the_last_task_is_kept_once() {
        let (first, second) = (Waker::from(Arc::new(Task::default())), Waker::from(Arc::new(Task::default())));
        let mut slot = None;
        assert!(super::register(&mut slot, &Context::from_waker(&first)));
        assert!(!super::register(&mut slot, &Context::from_waker(&first)));
        assert!(super::register(&mut slot, &Context::from_waker(&second)));
        assert!(slot.is_some_and(|kept| kept.will_wake(&second)));
    }

    /// Each task that waits is kept once.
    #[cfg(all(feature = "websocket", feature = "client"))]
    #[test]
    fn each_waiting_task_is_kept_once() {
        let (first, second) = (Waker::from(Arc::new(Task::default())), Waker::from(Arc::new(Task::default())));
        let mut wakers = vec![];
        for waker in [&first, &second, &first] {
            super::register_among(&mut wakers, &Context::from_waker(waker));
        }
        assert_eq!(wakers.len(), 2);
        assert!(wakers[0].will_wake(&first) && wakers[1].will_wake(&second));
    }
}
