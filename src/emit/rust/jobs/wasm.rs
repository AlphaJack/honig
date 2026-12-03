//! WebAssembly in a browser has no threads: one job after the other.

/// Returns `run` of each of `items`, in their order.
pub(in crate::emit::rust) fn each<I: Sync, T: Send>(items: &[I], run: impl Fn(&I) -> T + Sync) -> Vec<T> {
    items.iter().map(run).collect()
}
