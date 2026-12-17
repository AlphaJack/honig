//! The time each `pattern` match on a thread may take: the `max_pattern_time` of the server or client whose message
//! the thread decodes.

use std::cell::Cell;
use std::time::Duration;

thread_local! {
    static LIMIT: Cell<Option<Duration>> = const { Cell::new(None) };
}

/// Returns the time a pattern match on this thread may take.
#[cfg(any(feature = "pattern", all(feature = "websockets", any(feature = "client", feature = "server"))))]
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
pub fn limited<F: Future>(limit: Option<Duration>, fut: F) -> impl Future<Output = F::Output> {
    Limited { limit, fut }
}

pin_project_lite::pin_project! {
    /// The future of [`limited`]. It stores `fut` once: an `async fn` would store it twice, as its argument and pinned.
    struct Limited<F> {
        limit: Option<Duration>,
        #[pin]
        fut: F,
    }
}

impl<F: Future> Future for Limited<F> {
    type Output = F::Output;

    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<F::Output> {
        let this = self.project();
        let _outer = Limit::set(*this.limit);
        this.fut.poll(cx)
    }
}

#[cfg(test)]
mod tests {
    use std::future::Ready;

    #[test]
    fn a_limited_future_stores_its_future_once() {
        let limited = super::limited(None, std::future::ready([0_u8; 1024]));
        assert!(size_of_val(&limited) < 2 * size_of::<Ready<[u8; 1024]>>(), "{} bytes", size_of_val(&limited));
    }

    /// The limit is back to the caller's once `within` returns.
    #[test]
    fn the_limit_ends_with_within() {
        let limit = Some(std::time::Duration::from_secs(1));
        assert_eq!(super::within(limit, || super::LIMIT.get()), limit);
        assert_eq!(super::LIMIT.get(), None);
    }
}
