//! Native targets. Futures and transports are `Send` and `Sync`. A thread wakes a task after a wait.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};
use std::{future::Future, pin::Pin};

use futures_core::Stream;

/// `Send` except on `wasm32`. There browser fetch futures are `!Send`.
pub trait MaybeSend: Send {}
impl<T: Send + ?Sized> MaybeSend for T {}

/// `Sync` everywhere except `wasm32`. See [`MaybeSend`].
pub trait MaybeSync: Sync {}
impl<T: Sync + ?Sized> MaybeSync for T {}

/// A future that is `Send` except on `wasm32`.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Returns the time since the first call: a clock that never goes back.
#[cfg(all(feature = "client", feature = "base64"))]
pub(crate) fn now() -> Duration {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed()
}

/// Waits `delay` under any executor. One thread for the process wakes each task at its deadline.
pub(crate) fn sleep(delay: Duration) -> Sleep {
    static IDS: AtomicU64 = AtomicU64::new(0);
    Sleep { until: Instant::now() + delay, id: IDS.fetch_add(1, Ordering::Relaxed), waiting: None, seen: 0 }
}

/// The future [`sleep`] returns.
pub(crate) struct Sleep {
    until: Instant,
    /// Tells two sleeps with the same deadline apart in the queue of the timer thread.
    id: u64,
    /// The waker it put in that queue.
    waiting: Option<Waker>,
    /// [`FIRED`] when it put that waker in the queue.
    seen: u64,
}

/// How many times the timer thread has woken due sleeps. A sleep in the queue is not due while it stays the same, so
/// a select that polls the sleep on each wake of its task reads no clock.
static FIRED: AtomicU64 = AtomicU64::new(0);

/// The queue of the timer thread, and the signal that it must look at the queue before it planned to.
struct Timers {
    queue: Mutex<Queue>,
    changed: Condvar,
}

/// The waiting sleeps by deadline and id with the task each wakes, and when the timer thread looks at them next.
#[derive(Default)]
struct Queue {
    sleeps: BTreeMap<(Instant, u64), Waker>,
    /// `None` while the timer thread waits with no deadline.
    wakes_at: Option<Instant>,
}

impl Queue {
    /// Adds the sleep `key`. Returns whether the timer thread must wake to see it: one that wakes before its deadline
    /// sees it then.
    fn insert(&mut self, key: (Instant, u64), waker: Waker) -> bool {
        let sooner = self.wakes_at.is_none_or(|at| key.0 < at);
        self.sleeps.insert(key, waker);
        sooner
    }
}

/// Returns the timers. The first call starts the thread that wakes them.
fn timers() -> &'static Timers {
    static TIMERS: OnceLock<Timers> = OnceLock::new();
    TIMERS.get_or_init(|| {
        std::thread::spawn(|| wake_due(timers()));
        Timers { queue: Mutex::new(Queue::default()), changed: Condvar::new() }
    })
}

/// Wakes each task at its deadline: forever, on the timer thread. A task is woken outside the lock, since waking it may
/// poll it.
fn wake_due(t: &Timers) {
    let lock = || t.queue.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        let now = Instant::now();
        let mut queue = lock();
        let later = queue.sleeps.split_off(&(now, u64::MAX));
        let due = std::mem::replace(&mut queue.sleeps, later);
        if due.is_empty() {
            let next = queue.sleeps.first_key_value().map(|((until, _), _)| *until);
            queue.wakes_at = next;
            match next {
                Some(until) => drop(t.changed.wait_timeout(queue, until - now)),
                None => drop(t.changed.wait(queue)),
            }
        } else {
            // It looks at the queue again before it waits.
            queue.wakes_at = Some(now);
            drop(queue);
            FIRED.fetch_add(1, Ordering::Release);
            due.into_values().for_each(Waker::wake);
        }
    }
}

impl Future for Sleep {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let fired = FIRED.load(Ordering::Acquire);
        if fired == self.seen && self.waiting.as_ref().is_some_and(|w| w.will_wake(cx.waker())) {
            return Poll::Pending;
        }
        if Instant::now() >= self.until {
            return Poll::Ready(());
        }
        // A sleep polled again by the same task, as a select polls it on each wake, is already in the queue.
        self.seen = fired;
        if !crate::waker::register(&mut self.waiting, cx) {
            return Poll::Pending;
        }
        let t = timers();
        let sooner =
            t.queue.lock().unwrap_or_else(PoisonError::into_inner).insert((self.until, self.id), cx.waker().clone());
        if sooner {
            t.changed.notify_one();
        }
        Poll::Pending
    }
}

impl Drop for Sleep {
    fn drop(&mut self) {
        if self.waiting.is_some() {
            timers().queue.lock().unwrap_or_else(PoisonError::into_inner).sleeps.remove(&(self.until, self.id));
        }
    }
}

/// Returns `items` with `beat()` after each quiet `every`.
pub(crate) fn keep_alive<S>(items: S, every: Duration, beat: fn() -> S::Item) -> impl Stream<Item = S::Item>
where
    S: Stream + Unpin + Send,
{
    KeepAlive { items, every, beat, quiet: None }
}

/// Items with a beat after each quiet `every`.
struct KeepAlive<S, T> {
    items: S,
    every: Duration,
    beat: fn() -> T,
    /// The wait that runs while the next item is awaited. An item or a beat starts the next one.
    quiet: Option<Sleep>,
}

impl<S: Stream + Unpin> Stream for KeepAlive<S, S::Item> {
    type Item = S::Item;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<S::Item>> {
        let this = self.get_mut();
        if let Poll::Ready(item) = Pin::new(&mut this.items).poll_next(cx) {
            this.quiet = None;
            return Poll::Ready(item);
        }
        let quiet = this.quiet.get_or_insert_with(|| sleep(this.every));
        std::task::ready!(Pin::new(quiet).poll(cx));
        this.quiet = None;
        Poll::Ready(Some((this.beat)()))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::task::Wake;

    use super::*;

    /// A task that counts its wakes. Its `Arc` count says who still holds its waker.
    #[derive(Default)]
    struct Task(AtomicU64);

    impl Wake for Task {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// `n` items with a pending poll before each.
    struct Turns(u32, bool);

    impl Stream for Turns {
        type Item = u32;

        fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<u32>> {
            self.1 = !self.1;
            match (self.1, self.0) {
                (true, _) => Poll::Pending,
                (false, 0) => Poll::Ready(None),
                (false, n) => {
                    self.0 = n - 1;
                    Poll::Ready(Some(n))
                }
            }
        }
    }

    #[test]
    fn a_keep_alive_holds_no_task_after_its_items() {
        let task = Arc::new(Task::default());
        let waker = Waker::from(Arc::clone(&task));
        let mut cx = Context::from_waker(&waker);
        let mut beats = std::pin::pin!(keep_alive(Turns(500, false), Duration::from_secs(20), || 0));
        let mut items = 0;
        loop {
            match beats.as_mut().poll_next(&mut cx) {
                Poll::Ready(Some(_)) => items += 1,
                Poll::Ready(None) => break,
                Poll::Pending => {}
            }
        }
        assert_eq!(items, 500);
        drop(waker);
        assert_eq!(Arc::strong_count(&task), 1, "each wait still holds the task");
        assert_eq!(task.0.load(Ordering::Relaxed), 0);
    }

    /// A stream that never yields.
    struct Quiet;

    impl Stream for Quiet {
        type Item = u32;

        fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<u32>> {
            Poll::Pending
        }
    }

    #[test]
    fn a_quiet_stream_beats() {
        let mut beats = keep_alive(Quiet, Duration::from_millis(10), || 0);
        assert_eq!(crate::block_on(std::future::poll_fn(|cx| Pin::new(&mut beats).poll_next(cx))), Some(0));
    }

    /// The timer thread wakes for a sleep due before the time it planned to wake, and not for one due after.
    #[test]
    fn only_an_earlier_deadline_wakes_the_timer_thread() {
        let waker = Waker::from(Arc::new(Task::default()));
        let now = Instant::now();
        let at = now + Duration::from_secs(20);
        let mut queue = Queue::default();
        assert!(queue.insert((at, 0), waker.clone()), "a thread with no deadline");
        queue.wakes_at = Some(at);
        assert!(!queue.insert((at + Duration::from_secs(1), 1), waker.clone()), "a later deadline");
        assert!(queue.insert((now + Duration::from_secs(19), 2), waker), "an earlier deadline");
    }

    /// A short sleep ends on time while the timer thread waits for a long one.
    #[test]
    fn a_short_sleep_ends_while_a_long_one_waits() {
        let task = Arc::new(Task::default());
        let waker = Waker::from(Arc::clone(&task));
        let mut long = std::pin::pin!(sleep(Duration::from_secs(60)));
        assert!(long.as_mut().poll(&mut Context::from_waker(&waker)).is_pending());
        let started = Instant::now();
        crate::block_on(sleep(Duration::from_millis(10)));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// A queued sleep polled again by its task waits for the timer thread, even past its deadline: it reads no clock.
    #[test]
    fn a_queued_sleep_waits_for_the_timer_thread() {
        let waker = Waker::from(Arc::new(Task::default()));
        let mut cx = Context::from_waker(&waker);
        loop {
            let mut short = std::pin::pin!(sleep(Duration::from_millis(1)));
            assert!(short.as_mut().poll(&mut cx).is_pending());
            // While the test keeps the queue, the timer thread wakes no sleep.
            let queue = timers().queue.lock().unwrap_or_else(PoisonError::into_inner);
            if FIRED.load(Ordering::Acquire) != short.seen {
                continue;
            }
            while Instant::now() < short.until {
                std::hint::spin_loop();
            }
            assert!(short.as_mut().poll(&mut cx).is_pending());
            drop(queue);
            break;
        }
    }

    /// The clock moves on.
    #[cfg(all(feature = "client", feature = "base64"))]
    #[test]
    fn the_clock_moves_on() {
        let start = now();
        let wait = Instant::now();
        while wait.elapsed() < Duration::from_millis(1) {
            std::hint::spin_loop();
        }
        assert!(now() > start);
    }
}

/// The transports of the browser: none outside wasm32, where `GlooTransport` sends through `fetch`.
pub mod browser {}
