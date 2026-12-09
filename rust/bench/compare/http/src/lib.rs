//! The HTTP clients, measured.
//!
//! The harness is a library so that a second crate can add clients that
//! need a registry — `ureq`, `reqwest`, `nyquest` — and be measured on
//! the same server, with the same request, by the same code that
//! measures the clients this repository ships. The two crates are
//! separate because one of them cannot be built on a machine with no
//! route to crates.io, and the other can be built nowhere else.

pub mod backends;
pub mod server;
pub mod stats;

use std::time::{Duration, Instant};


/// How the measurement is to be run.
pub struct Options {
    /// The URL every client is asked for. Empty means the harness
    /// starts its own server.
    pub url: String,
    /// How many requests each measurement makes.
    pub requests: usize,
    /// A file the server writes one line per connection to, for a
    /// server the harness does not run.
    pub connection_log: Option<String>,
}

/// One measurement.
pub struct Row {
    pub name: &'static str,
    pub mode: &'static str,
    pub connections: u64,
    pub summary: stats::Summary,
    pub per_second: f64,
}

/// Runs every client and prints the table.
pub fn run(clients: Vec<(&'static str, backends::Factory)>, options: Options) {
    // Either the server this harness starts, or one that is already
    // running — a TLS one, for the measurement that needs TLS.
    let server = match options.url.is_empty() {
        true => match server::Server::start() {
            Ok(server) => Some(server),
            Err(error) => {
                eprintln!("cannot start the server: {error}");
                std::process::exit(1);
            }
        },
        false => None,
    };
    let target = match options.url.is_empty() {
        true => server.as_ref().unwrap().url("/hello"),
        false => options.url.clone(),
    };
    let requests = options.requests;

    println!("nanobase — the HTTP clients, measured");
    println!("target      {target}");
    println!("requests    {requests} per measurement");
    #[cfg(feature = "libcurl")]
    println!("libcurl     {}", backends::libcurl::version());
    println!();

    let mut rows: Vec<Row> = Vec::new();

    for (name, factory) in clients {
        // A client that cannot speak the scheme of the target is
        // reported as such, not as a failure.
        let probe = match factory() {
            Ok(client) => client,
            Err(error) => {
                eprintln!("skipping {name}: {error}");
                continue;
            }
        };
        if !probe.supports(&target) {
            println!("{name}: no TLS in this client, skipped");
            continue;
        }
        drop(probe);

        // Warm up: the first request pays for the page faults, the
        // connection and the DNS cache, and it is not what is being
        // measured.
        {
            let mut client = match factory() {
                Ok(client) => client,
                Err(error) => {
                    eprintln!("skipping {name}: {error}");
                    continue;
                }
            };
            for _ in 0..5 {
                let _ = client.get(&target);
            }
        }

        // Cold: a new client every time.
        //
        // The sample covers the client as well as the request. A
        // client that has to be built for every request — a transport
        // that spawns a process, a client that configures its own
        // trust store — is paying that cost on every request, and
        // leaving it out of the sample would make it look cheaper than
        // it is. The throughput figure has always counted it.
        let before = connections_now(&server, &options.connection_log);
        let mut samples: Vec<Duration> = Vec::with_capacity(requests);
        let mut failures = 0_u64;
        let mut first_error: Option<String> = None;
        let started = Instant::now();
        for _ in 0..requests {
            let moment = Instant::now();
            let mut client = match factory() {
                Ok(client) => client,
                Err(error) => {
                    eprintln!("skipping {name}: {error}");
                    break;
                }
            };
            match client.get(&target) {
                Ok(_) => samples.push(moment.elapsed()),
                Err(error) => {
                    failures += 1;
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        let cold_elapsed = started.elapsed();
        let cold_connections = connections_now(&server, &options.connection_log) - before;

        // Warm: one client, reused.
        let before = connections_now(&server, &options.connection_log);
        let mut samples_warm: Vec<Duration> = Vec::with_capacity(requests);
        let mut client = match factory() {
            Ok(client) => client,
            Err(error) => {
                eprintln!("skipping {name}: {error}");
                continue;
            }
        };
        let started = Instant::now();
        for _ in 0..requests {
            let moment = Instant::now();
            match client.get(&target) {
                Ok(_) => samples_warm.push(moment.elapsed()),
                Err(error) => {
                    failures += 1;
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        let warm_elapsed = started.elapsed();
        let warm_connections = connections_now(&server, &options.connection_log) - before;
        if failures > 0 {
            eprintln!(
                "warning: {name} failed {failures} of {} requests; first: {}",
                requests * 2,
                first_error.unwrap_or_default()
            );
        }

        rows.push(Row {
            name,
            mode: "cold",
            connections: cold_connections,
            summary: stats::Summary::of(&mut samples),
            per_second: requests as f64 / cold_elapsed.as_secs_f64(),
        });
        rows.push(Row {
            name,
            mode: "warm",
            connections: warm_connections,
            summary: stats::Summary::of(&mut samples_warm),
            per_second: requests as f64 / warm_elapsed.as_secs_f64(),
        });
    }

    println!(
        "{:<40} {:<5} {:>7} {:>11} {:>11} {:>11} {:>11} {:>11}",
        "client", "mode", "conns", "p50", "p95", "p99", "mean", "req/s"
    );
    println!("{}", "-".repeat(108));
    for row in &rows {
        println!(
            "{:<40} {:<5} {:>7} {:>11} {:>11} {:>11} {:>11} {:>11}",
            row.name,
            row.mode,
            row.connections,
            stats::human(row.summary.p50),
            stats::human(row.summary.p95),
            stats::human(row.summary.p99),
            stats::human(row.summary.mean),
            format!("{:.0}", row.per_second),
        );
    }
    println!();
    println!("conns is how many connections the server opened for that measurement.");
}

/// How many connections the server has seen so far.
fn connections_now(server: &Option<server::Server>, log: &Option<String>) -> u64 {
    match (server, log) {
        (Some(server), _) => server.connections(),
        (None, Some(path)) => std::fs::read_to_string(path)
            .map(|text| text.lines().filter(|line| !line.trim().is_empty()).count() as u64)
            .unwrap_or(0),
        _ => 0,
    }
}
