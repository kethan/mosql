//! The HTTP clients this repository can build without a registry.
//!
//! The clients that need crates.io are measured by the `http-market`
//! crate, on the same server, with the same code.

use http_compare::{backends, Options};

fn main() {
    let mut options = Options {
        url: String::new(),
        requests: 300,
        connection_log: None,
    };

    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--url" => options.url = arguments.next().unwrap_or_default(),
            "-n" | "--requests" => {
                options.requests = arguments
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(options.requests)
            }
            "--connection-log" => options.connection_log = arguments.next(),
            other => {
                eprintln!("unknown argument: {other}");
                eprintln!("usage: http-compare [--url URL] [-n COUNT] [--connection-log FILE]");
                std::process::exit(2);
            }
        }
    }

    http_compare::run(backends::all(), options);
}
