//! The time each `pattern` match on a thread may take: the `max_pattern_time` of the server or client whose message
//! the thread decodes.

use std::cell::Cell;
use std::time::Duration;

thread_local! {
    static LIMIT: Cell<Option<Duration>> = const { Cell::new(None) };
}

/// Returns the time a pattern match on this thread may take.
#[cfg(feature = "pattern")]
pub(crate) fn limit() -> Option<Duration> {
    LIMIT.get()
}

/// The limit of the thread until it drops: then the limit of the caller is back, also after a panic.
struct Limit(Option<Duration>);

impl Limit {
    fn set(limit: Option<Duration>) -> Self {
        Self(LIMIT.replace(limit))
    }
}

impl Drop for Limit {
    fn drop(&mut self) {
        LIMIT.set(self.0);
    }
}

/// Runs `f` with each pattern match it makes limited to `limit`.
pub(crate) fn within<R>(limit: Option<Duration>, f: impl FnOnce() -> R) -> R {
    let _outer = Limit::set(limit);
    f()
}

/// Runs `fut` with each pattern match it makes limited to `limit`. A generated client decodes its responses in it.
pub async fn limited<F: Future>(limit: Option<Duration>, fut: F) -> F::Output {
    let mut fut = std::pin::pin!(fut);
    std::future::poll_fn(|cx| {
        let _outer = Limit::set(limit);
        fut.as_mut().poll(cx)
    })
    .await
}
