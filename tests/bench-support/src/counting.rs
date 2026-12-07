//! A global allocator that counts the allocations and the bytes held of each thread.
//!
//! A test binary or a bench installs it with `#[global_allocator] static ALLOC: Counting = Counting;` and
//! measures with [`start`].

#![expect(unsafe_code, reason = "a global allocator is an unsafe trait; this one only counts, then calls mimalloc")]

use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use mimalloc::MiMalloc;

// The allocations of this thread, the bytes it holds and the most it held.
thread_local! {
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
    static LIVE: Cell<isize> = const { Cell::new(0) };
    static PEAK: Cell<isize> = const { Cell::new(0) };
}

/// Whether allocations are counted: only between [`start`] and [`Mark::stop`]. Timed rounds pay one atomic load per
/// allocation and no thread-local, so counting does not tilt the time of the side that allocates more.
static COUNTING: AtomicBool = AtomicBool::new(false);

fn held(change: isize, allocation: bool) {
    if !COUNTING.load(Ordering::Relaxed) {
        return;
    }
    LIVE.try_with(|live| {
        let now = live.get() + change;
        live.set(now);
        PEAK.try_with(|peak| peak.set(peak.get().max(now))).ok();
    })
    .ok();
    if allocation {
        ALLOCS.try_with(|n| n.set(n.get() + 1)).ok();
    }
}

fn signed(n: usize) -> isize {
    isize::try_from(n).unwrap_or(isize::MAX)
}

/// The counting allocator. Every call goes to mimalloc: with a slow allocator both sides of a time bench pay for it,
/// which hides the work that only one of them does.
#[derive(Debug)]
pub struct Counting;

// SAFETY: every call goes to `MiMalloc` as it is.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        held(signed(layout.size()), true);
        // SAFETY: the caller keeps the contract of `GlobalAlloc::alloc`.
        unsafe { MiMalloc.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        held(-signed(layout.size()), false);
        // SAFETY: the caller keeps the contract of `GlobalAlloc::dealloc`.
        unsafe { MiMalloc.dealloc(ptr, layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        held(signed(layout.size()), true);
        // SAFETY: the caller keeps the contract of `GlobalAlloc::alloc_zeroed`.
        unsafe { MiMalloc.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        held(signed(new_size) - signed(layout.size()), true);
        // SAFETY: the caller keeps the contract of `GlobalAlloc::realloc`.
        unsafe { MiMalloc.realloc(ptr, layout, new_size) }
    }
}

/// Where a measurement of this thread began.
#[derive(Debug)]
pub struct Mark {
    allocs: u64,
    live: isize,
}

/// Starts counting the allocations of this thread.
#[must_use]
pub fn start() -> Mark {
    let mark = Mark { allocs: ALLOCS.with(Cell::get), live: LIVE.with(Cell::get) };
    PEAK.with(|p| p.set(mark.live));
    COUNTING.store(true, Ordering::Relaxed);
    mark
}

impl Mark {
    /// Stops counting. Returns the allocations of this thread since [`start`] and the most bytes it held beyond what
    /// it held then.
    #[must_use]
    pub fn stop(self) -> (u64, isize) {
        COUNTING.store(false, Ordering::Relaxed);
        (ALLOCS.with(Cell::get) - self.allocs, PEAK.with(Cell::get) - self.live)
    }
}
