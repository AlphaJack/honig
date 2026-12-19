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
use e2e::asyncapi_live_orders::api::types::Track;
macro_rules! union {
    ($n:ident, $buf:ident) => {
        enum $n { A(Subscribe), B(Track) }
        impl<'de> serde::Deserialize<'de> for $n {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let v = Content::$buf(d)?;
                match v.tag("type").as_deref() {
                    Some("subscribe") => v.decode_into(Self::A),
                    Some("track") => v.decode_into(Self::B),
                    _ => Err(serde::de::Error::custom("no variant")),
                }
            }
        }
    };
}
union!(ByExact, exact);
union!(ByMembers, members);
struct Captured;
impl<'de> serde::Deserialize<'de> for Captured {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> { Content::members(d).map(|_| Captured) }
}
struct Tagged;
impl<'de> serde::Deserialize<'de> for Tagged {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Content::members(d)?;
        v.tag("type").map(|_| Tagged).ok_or_else(|| serde::de::Error::custom("no tag"))
    }
}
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
    run("union exact: honig from_slice", || matches!(honig::__private::from_slice::<ByExact>(m), Ok(ByExact::A(_))));
    run("union members: honig from_slice", || matches!(honig::__private::from_slice::<ByMembers>(m), Ok(ByMembers::A(_))));
    run("step: outer pass (IgnoredAny)", || honig::__private::from_slice::<serde::de::IgnoredAny>(m).is_ok());
    run("step: + members capture", || honig::__private::from_slice::<Captured>(m).is_ok());
    run("step: + tag", || honig::__private::from_slice::<Tagged>(m).is_ok());
    run("step: + branch (whole union)", || honig::__private::from_slice::<ByMembers>(m).is_ok());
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
