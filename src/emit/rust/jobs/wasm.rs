//! WebAssembly in a browser has no threads: one job after the other.

/// Returns `run` of each of `items`, in their order.
pub(in crate::emit::rust) fn each<I: Sync, T: Send>(items: &[I], run: impl Fn(&I) -> T + Sync) -> Vec<T> {
    items.iter().map(run).collect()
}

#[cfg(test)]
mod tests {
    /// Each item gets its job, in the order of the items.
    #[test]
    fn each_runs_every_item_in_order() {
        assert_eq!(super::each(&[3, 1, 2], |n| n * 10), [30, 10, 20]);
    }
}
