//! Measure the pinned TZif decoder allocation envelope in an isolated test binary.
#![allow(unsafe_code)]
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    collections::BTreeSet,
};
struct Meter;
thread_local! {static ENABLED:Cell<bool>=const{Cell::new(false)};static LIVE:Cell<usize>=const{Cell::new(0)};static PEAK:Cell<usize>=const{Cell::new(0)};}
fn add(n: usize) {
    let _ = ENABLED.try_with(|on| {
        if on.get() {
            LIVE.with(|v| {
                let next = v.get() + n;
                v.set(next);
                PEAK.with(|p| p.set(p.get().max(next)));
            });
        }
    });
}
fn remove(n: usize) {
    let _ = ENABLED.try_with(|on| {
        if on.get() {
            LIVE.with(|v| v.set(v.get().saturating_sub(n)));
        }
    });
}
// This test-only allocator forwards the exact System layout and pointer;
// thread-local counters observe allocations only inside a decoder call.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            add(l.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        remove(l.size());
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, n) };
        if !q.is_null() {
            remove(l.size());
            add(n);
        }
        q
    }
}
#[global_allocator]
static ALLOC: Meter = Meter;
#[test]
fn every_pinned_zone_fits_the_admitted_decoder_envelope() {
    let mut seen = BTreeSet::new();
    let mut maximum = 0;
    for name in jiff_tzdb::available() {
        let (name, data) = jiff_tzdb::get(name).unwrap();
        if !seen.insert(data) {
            continue;
        }
        LIVE.with(|v| v.set(0));
        PEAK.with(|v| v.set(0));
        ENABLED.with(|v| v.set(true));
        let result = jiff::tz::TimeZone::tzif(name, data);
        ENABLED.with(|v| v.set(false));
        let peak = PEAK.with(Cell::get);
        assert!(result.is_ok(), "{name}");
        let limit = 32 * data.len() + 65536;
        assert!(peak <= limit, "{name}: peak={peak} envelope={limit}");
        maximum = maximum.max(peak);
    }
    assert!(seen.len() > 300);
    println!(
        "unique_zone_payloads={} maximum_decoder_peak_bytes={maximum}",
        seen.len()
    );
}
