//! Size step 1: argument parsing, one println, one fsync-able fs op and one
//! flock round-trip. The minimum any CLI subcommand needs.
use fm_probe::{lock, store};
use std::path::PathBuf;

fn main() {
    let path: PathBuf = std::env::args().nth(1).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    match lock::FileLock::acquire(&path.join("fm-probe-cli.lock")) {
        Ok(_l) => {
            println!("ok");
            if let Err(e) = store::sync_dir(&path) {
                eprintln!("{}", e);
            }
        }
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    }
}
