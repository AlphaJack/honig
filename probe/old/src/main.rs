use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;
use e2e::asyncapi_live_orders::api::types::{OrdersClientMessage, Subscribed, SubscribedStatus};
struct C; static N: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for C {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { N.fetch_add(1, Relaxed); unsafe { System.alloc(l) } }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { unsafe { System.dealloc(p, l) } }
}
#[global_allocator] static A: C = C;
const M: &[u8] = br#"{"type":"subscribe","orderId":"A-17"}"#;
fn run(name: &str, f: impl Fn() -> bool) {
    let a = N.load(Relaxed); assert!(f()); let per = N.load(Relaxed) - a;
    let mut best = f64::MAX;
    for _ in 0..15 { let t = Instant::now(); for _ in 0..200_000 { std::hint::black_box(f()); } best = best.min(t.elapsed().as_nanos() as f64 / 200_000.0); }
    println!("{name:12} {per:2} allocs {best:7.1} ns");
}
fn main() {
    let m = std::hint::black_box(M);
    let dec = || honig::websocket::decode_json::<OrdersClientMessage>(honig::websocket::Message::Text(String::from_utf8(m.to_vec()).unwrap()));
    run("decode", || dec().is_ok());
    run("sonic direct", || sonic_rs::from_slice::<OrdersClientMessage>(m).is_ok());
    run("serde direct", || serde_json::from_slice::<OrdersClientMessage>(m).is_ok());
    run("encode", || honig::websocket::encode_json(Subscribed::new("A-17".to_owned(), SubscribedStatus::Packed)).is_ok());
}
