//! The distribution of a set of latencies.
//!
//! The average is not reported on its own: a client that answers in
//! 40 microseconds most of the time and 40 milliseconds once in a
//! hundred has a fine average and a terrible tail, and the tail is what
//! a person waiting on a request actually experiences.

use std::time::Duration;

/// The percentiles of a set of samples: the median, the ninety-fifth,
/// the ninety-ninth, and the mean.
pub struct Summary {
    pub p50: Duration,
    pub p95: Duration,
    pub p99: Duration,
    pub mean: Duration,
    pub fastest: Duration,
    pub slowest: Duration,
}

impl Summary {
    /// Summarises a set of samples. The samples are sorted in place.
    pub fn of(samples: &mut [Duration]) -> Summary {
        samples.sort_unstable();
        let nanos: Vec<u64> = samples.iter().map(|d| d.as_nanos() as u64).collect();
        let at = |p: f64| -> u64 {
            if nanos.is_empty() {
                return 0;
            }
            let index = (((nanos.len() - 1) as f64) * p).round() as usize;
            nanos[index]
        };
        let sum: u64 = nanos.iter().sum();
        Summary {
            p50: Duration::from_nanos(at(0.50)),
            p95: Duration::from_nanos(at(0.95)),
            p99: Duration::from_nanos(at(0.99)),
            mean: Duration::from_nanos(sum / nanos.len().max(1) as u64),
            fastest: Duration::from_nanos(nanos.first().copied().unwrap_or(0)),
            slowest: Duration::from_nanos(nanos.last().copied().unwrap_or(0)),
        }
    }
}

/// A duration, in the unit that reads best at that size.
pub fn human(duration: Duration) -> String {
    let nanos = duration.as_nanos() as f64;
    if nanos < 1_000.0 {
        format!("{nanos:.0} ns")
    } else if nanos < 1_000_000.0 {
        format!("{:.2} us", nanos / 1_000.0)
    } else if nanos < 1_000_000_000.0 {
        format!("{:.2} ms", nanos / 1_000_000.0)
    } else {
        format!("{:.2} s", nanos / 1_000_000_000.0)
    }
}
