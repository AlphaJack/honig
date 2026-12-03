//! Each job on a thread of its own.

/// Returns `run` of each of `items`, in their order, each run on a thread of its own. A panic of a run goes on in the
/// caller.
pub(in crate::emit::rust) fn each<I: Sync, T: Send>(items: &[I], run: impl Fn(&I) -> T + Sync) -> Vec<T> {
    let run = &run;
    std::thread::scope(|s| {
        let handles: Vec<_> = items.iter().map(|item| s.spawn(move || on_own_thread(|| run(item)))).collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect()
    })
}

/// Runs `job`, the whole work of a thread that [`each`] started. The scaling benches count the instructions of a call
/// of this name, as they count those of a phase on the main thread.
#[inline(never)]
fn on_own_thread<T>(job: impl FnOnce() -> T) -> T {
    job()
}
