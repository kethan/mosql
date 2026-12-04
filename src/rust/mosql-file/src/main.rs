//! `mosql-file` CLI entry point.
//!
//! ```text
//! mosql-file <file | -> <command> [args...] [flags...]
//! mosql-file --db <dir> <collection> <command> [args...] [flags...]
//! mosql-file --db <dir> collections
//! mosql-file --db <dir> drop <collection>
//! mosql-file --stdio
//! ```
//!
//! Commands: find, find-one, count, distinct, insert, update, update-one,
//! delete, delete-one, aggregate.
//!
//! Release builds are `panic = "abort"` and start at the C `main` symbol so the
//! Rust runtime shim (and its ~280 KB of std) is never linked.

#![cfg_attr(not(any(test, feature = "std-panic")), no_std)]
#![cfg_attr(not(any(test, feature = "std-panic")), no_main)]

extern crate alloc;
#[cfg(any(test, feature = "std-panic"))]
extern crate std;

#[cfg(not(any(test, feature = "std-panic")))]
mod entry {
    /// C entry point: wire up argv, then hand over to the CLI.
    #[no_mangle]
    pub extern "C" fn main(argc: i32, argv: *const *const u8) -> i32 {
        // On Windows the C runtime does not hand out `argv`; the real command
        // line is read with `GetCommandLineW` inside `sys::args`.
        #[cfg(unix)]
        mosql_file::sys::set_args(argc, argv);
        #[cfg(windows)]
        let _ = (argc, argv);
        let args = mosql_file::sys::args();
        mosql_file::cli::run_and_exit(args)
    }
}

#[cfg(any(test, feature = "std-panic"))]
fn main() {
    let args: std::vec::Vec<std::string::String> = std::env::args().collect();
    mosql_file::cli::run_and_exit(args);
}
