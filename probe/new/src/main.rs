use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;
use e2e::asyncapi_live_orders::api::types::{OrdersClientMessage, Subscribe};
use honig::__private::Content;
struct C; static N: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for C {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { N.fetch_add(1, Relaxed); unsafe { System.alloc(l) } }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { unsafe { System.dealloc(p, l) } }
}
#[global_allocator] static A: C = C;
const M: &[u8] = br#"{"type":"subscribe","orderId":"A-17"}"#;
fn run(name: &str, f: impl Fn() -> bool) {
    let a = N.load(Relaxed); assert!(f(), "{name}"); let per = N.load(Relaxed) - a;
    let mut best = f64::MAX;
    for _ in 0..15 { let t = Instant::now(); for _ in 0..200_000 { std::hint::black_box(f()); } best = best.min(t.elapsed().as_nanos() as f64 / 200_000.0); }
    println!("{name:34} {per:2} allocs {best:7.1} ns");
}
fn main() {
    let m = std::hint::black_box(M);
    run("union: honig from_slice", || honig::__private::from_slice::<OrdersClientMessage>(m).is_ok());
    run("union: fits only", || honig::__private::fits::<OrdersClientMessage>(m).is_some());
    run("union: sonic direct", || sonic_rs::from_slice::<OrdersClientMessage>(m).is_ok());
    run("union: serde direct", || serde_json::from_slice::<OrdersClientMessage>(m).is_ok());
    run("branch: honig from_slice", || honig::__private::from_slice::<Subscribe>(m).is_ok());
    run("branch: fits only", || honig::__private::fits::<Subscribe>(m).is_some());
    run("branch: sonic direct", || sonic_rs::from_slice::<Subscribe>(m).is_ok());
    run("branch: serde direct", || serde_json::from_slice::<Subscribe>(m).is_ok());
    run("capture: Content::exact sonic", || { let mut d = sonic_rs::Deserializer::from_slice(m); Content::exact(&mut d).is_ok() });
    run("capture: Content::exact serde", || { let mut d = serde_json::Deserializer::from_slice(m); Content::exact(&mut d).is_ok() });
    run("capture+tag+branch (serde cap)", || { let mut d = serde_json::Deserializer::from_slice(m); let v = Content::exact(&mut d).unwrap(); v.tag("type").is_some() && v.decode::<Subscribe>().is_ok() });
}
