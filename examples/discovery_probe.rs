//! Compare batch publication with live Connect and Cast results, without signing in.
//! `cargo run --example discovery_probe -- [--batch] [runs]`

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let batch = args.iter().any(|arg| arg == "--batch");
    let runs = args
        .iter()
        .find_map(|arg| arg.parse::<usize>().ok())
        .unwrap_or(3);
    for run in 1..=runs {
        let start = Instant::now();
        let connect = AtomicU64::new(u64::MAX);
        let cast = AtomicU64::new(u64::MAX);
        let record = |rows: &[spotifast::zeroconf::Receiver]| {
            let ms = start.elapsed().as_millis() as u64;
            for row in rows {
                let first = if row.cast { &cast } else { &connect };
                first.fetch_min(ms, Ordering::Relaxed);
            }
        };
        let timeout = Duration::from_secs(3);
        let receivers = if batch {
            let rows = spotifast::zeroconf::discover(timeout)?;
            spotifast::zeroconf::resolve_receivers(rows)?
        } else {
            spotifast::zeroconf::discover_resolved(timeout, |rows| record(&rows))?
        };
        record(&receivers);
        let first = |time: &AtomicU64| match time.load(Ordering::Relaxed) {
            u64::MAX => "none".into(),
            ms => ms.to_string(),
        };
        println!(
            "run={run} mode={} first_cast_ms={} first_connect_ms={} complete_ms={} cast_count={} total_count={}",
            if batch { "batch" } else { "stream" },
            first(&cast),
            first(&connect),
            start.elapsed().as_millis(),
            receivers.iter().filter(|row| row.cast).count(),
            receivers.len()
        );
    }
    Ok(())
}
