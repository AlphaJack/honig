//! Jobs that share nothing they change: each on a thread of its own, or one after the other on a system without
//! threads.

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(any(target_arch = "wasm32", test))]
mod wasm;

#[cfg(not(target_arch = "wasm32"))]
use native as imp;
#[cfg(target_arch = "wasm32")]
use wasm as imp;

pub(super) use imp::each;
