// The same query as count.c / count_tuned.go, in Rust.
//
// This exists so the compiled comparison has a Rust row with the *same scope*
// as the C one: count rows where city == X, by walking bytes, no document tree.
// Without it, the only Rust in the table is mosql-file -- a full engine built
// with opt-level="z" -- being compared against a 130-line C scanner, and the
// difference gets blamed on the language.
//
// Two Rusts are worth knowing about:
//   * mosql-file: the general engine, size-optimised (opt-level="z"), and the
//     thing this benchmark series is actually about.
//   * this file: a scanner with C's scope, speed-optimised (opt-level=3).
// Comparing a language needs the second; the first is a product decision.
//
// Build: rustc -O -o count_rust count.rs

use std::env;
use std::fs::File;
use std::io::{BufRead, BufReader};

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: count_rust <file> <city>");
        std::process::exit(2);
    }
    let want = args[2].as_bytes();
    let key = br#""city":"#;

    let f = File::open(&args[1]).expect("open");
    let mut n: u64 = 0;

    for line in BufReader::with_capacity(1 << 16, f).split(b'\n') {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        let Some(i) = find(&line, key) else { continue };
        let mut v = &line[i + key.len()..];
        while let [b' ' | b'\t', rest @ ..] = v {
            v = rest;
        }
        let Some(rest) = v.strip_prefix(b"\"") else { continue };
        if rest.len() > want.len()
            && &rest[..want.len()] == want
            && rest[want.len()] == b'"'
        {
            n += 1;
        }
    }
    println!("{}", n);
}

/// memchr-free substring search; the stdlib has no public one.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}
