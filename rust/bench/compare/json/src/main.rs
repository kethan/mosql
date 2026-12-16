// The repository's JSON layer, measured: the hand-written scanner and writer
// against the serde_json-backed one.
//
// The method is the same as the rest of the benchmarks: best of N rounds,
// with the allocation and byte counters taken from the round that was
// fastest. The document is the one the repository's own benchmark uses.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use mosql::{parse_json, to_json, Value};

struct Counting;

static ALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(new_size as u64, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn best_of(rounds: usize, mut f: impl FnMut()) -> (f64, u64, u64) {
    let mut best = f64::INFINITY;
    let mut allocs = 0;
    let mut bytes = 0;
    for _ in 0..rounds {
        let a0 = ALLOCS.load(Ordering::Relaxed);
        let b0 = BYTES.load(Ordering::Relaxed);
        let start = Instant::now();
        f();
        let ns = start.elapsed().as_nanos() as f64;
        let a = ALLOCS.load(Ordering::Relaxed) - a0;
        let b = BYTES.load(Ordering::Relaxed) - b0;
        if ns < best {
            best = ns;
            allocs = a;
            bytes = b;
        }
    }
    (best, allocs, bytes)
}

/// The same document the repository's benchmark uses.
fn document() -> String {
    let mut s = String::new();
    s.push_str(r#"{"id":"u_8f2a91c4","name":"Ada Lovelace","email":"ada@example.com","#);
    s.push_str(r#""active":true,"score":99.5,"count":42,"big":9007199254740993,"neg":-17,"#);
    s.push_str(r#""nothing":null,"tags":["math","engine","analysis"],"#);
    s.push_str(
        r#""address":{"city":"London","postcode":"NW1 6XE","geo":{"lat":51.5237,"lon":-0.1585}},"#,
    );
    s.push_str(
        r#""bio":"She wrote the first algorithm intended for a machine.\nLine two.\tTabbed.","#,
    );
    s.push_str(r#""quotes":["Let us compute the Riemann sum","\"quoted\""],"#);
    s.push_str(
        r#""meta":{"createdAt":"2026-01-02T03:04:05Z","updatedAt":"2026-01-02T03:04:05Z"}}"#,
    );
    s
}

fn main() {
    let rounds: usize = std::env::var("ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(7);
    let n = 2_000usize;

    let text = document();

    let (parse_ns, parse_allocs, parse_bytes) = best_of(rounds, || {
        for _ in 0..n {
            let v: Value = parse_json(&text).expect("parse");
            std::hint::black_box(&v);
        }
    });
    let parse_ns = parse_ns / n as f64;

    let value: Value = parse_json(&text).expect("parse");

    let (write_ns, write_allocs, write_bytes) = best_of(rounds, || {
        for _ in 0..n {
            let s = to_json(&value);
            std::hint::black_box(&s);
        }
    });
    let write_ns = write_ns / n as f64;

    println!(
        "parse: {:.0} ns, {} allocs, {} B | write: {:.0} ns, {} allocs, {} B | doc: {} B",
        parse_ns,
        parse_allocs,
        parse_bytes,
        write_ns,
        write_allocs,
        write_bytes,
        text.len()
    );
}
