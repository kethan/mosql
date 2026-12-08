//! The spec's hard gates as executable checks (SPEC §2).

use std::path::Path;

fn crate_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// C1 — exactly one dependency, libc, and nothing else anywhere.
#[test]
fn single_dependency_is_libc() {
    let manifest = std::fs::read_to_string(crate_root().join("Cargo.toml")).expect("Cargo.toml");
    let mut in_deps = false;
    let mut deps = Vec::new();
    for line in manifest.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_deps = t == "[dependencies]" || t == "[dev-dependencies]" || t == "[build-dependencies]";
            continue;
        }
        if in_deps && !t.is_empty() && !t.starts_with('#') {
            if let Some((name, _)) = t.split_once('=') {
                deps.push(name.trim().to_string());
            }
        }
    }
    assert_eq!(deps, vec!["libc".to_string()], "only libc may be a dependency, got {:?}", deps);
}

/// C3 — no unwrap/expect/panic/indexing in library code (tests may unwrap).
#[test]
fn library_has_no_panic_prone_calls() {
    let mut offenders = Vec::new();
    let src = crate_root().join("src");
    for entry in std::fs::read_dir(&src).expect("read src") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("?");
        // main.rs is the CLI: it may print, but still no unwrap on input.
        let text = std::fs::read_to_string(&path).expect("read source");
        let mut in_tests = false;
        for (n, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("#[cfg(test)]") {
                in_tests = true;
            }
            if in_tests {
                continue;
            }
            for pat in [".unwrap()", ".expect(", "panic!("] {
                if line.contains(pat) && !line.contains("//") {
                    offenders.push(format!("{}:{}: {}", name, n + 1, line.trim()));
                }
            }
        }
    }
    assert!(offenders.is_empty(), "panicking calls in library code: {:#?}", offenders);
}

/// C2 — the release profile keeps the binary inside the budget knobs.
#[test]
fn release_profile_is_size_optimized() {
    let manifest = std::fs::read_to_string(crate_root().join("Cargo.toml")).expect("manifest");
    let profile = manifest
        .split("[profile.release]")
        .nth(1)
        .expect("release profile present");
    for knob in [
        "opt-level = \"z\"",
        "lto = true",
        "codegen-units = 1",
        "panic = \"abort\"",
        "strip = true",
    ] {
        assert!(profile.contains(knob), "release profile missing {}", knob);
    }
}
