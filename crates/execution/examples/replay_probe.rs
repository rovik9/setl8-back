//! Synthetic fixed-configuration retention/replay probe; not a launch-capacity benchmark.
use anyhow::{ensure, Result};
use serde_json::json;
use setl8_common::{AccountConfig, DrainPolicy, Input};
use setl8_evaluator_service::Runtime;
use std::time::Instant;

fn main() -> Result<()> {
    let config: AccountConfig =
        serde_json::from_slice(&std::fs::read(".local/demo/account.json")?)?;
    let args: Vec<String> = std::env::args().collect();
    let accounts: usize = args.get(1).map(|s| s.parse()).transpose()?.unwrap_or(100);
    let seconds: usize = args.get(2).map(|s| s.parse()).transpose()?.unwrap_or(600);
    ensure!(
        accounts > 0 && seconds > 0 && accounts <= 5000 && seconds <= 86400,
        "bounded probe arguments"
    );
    let mut events = Vec::new();
    for second in 0..seconds {
        let time = config.params.opened_time + second as i64;
        events.push(Input::Sample {
            market: 0,
            ts_ns: time as u64 * 1_000_000_000,
            value: 1_100_000_000_000_000_000 + second as i128 * 1_000_000_000_000,
            recv_ns: time as u64 * 1_000_000_000 + 1_000_000,
            digest: [0; 32],
        });
        if second % 10 == 9 {
            events.push(Input::Drain {
                policy: DrainPolicy::default(),
            });
        }
    }
    let mut runtimes = Vec::new();
    let mut latencies = Vec::new();
    let start = Instant::now();
    for _ in 0..accounts {
        let mut rt = Runtime::new(&config)?;
        for input in &events {
            let start = Instant::now();
            rt.apply(input)?;
            latencies.push(start.elapsed().as_micros());
        }
        runtimes.push(rt);
    }
    let process_us = start.elapsed().as_micros();
    latencies.sort();
    let start = Instant::now();
    for old in &runtimes {
        let mut rt = Runtime::new(&config)?;
        for input in &events {
            rt.apply(input)?;
        }
        ensure!(
            rt.view() == old.view()
                && rt.archive() == old.archive()
                && rt.intents() == old.intents(),
            "probe replay differed"
        );
    }
    let replay_us = start.elapsed().as_micros();
    let total = accounts * events.len();
    println!(
        "{}",
        serde_json::to_string_pretty(
            &json!({"scope":"synthetic in-process, one market, no positions/orders, no database, sequential accounts",
        "accounts":accounts,"source_seconds_per_account":seconds,"ordered_inputs":total,
        "process_us":process_us.to_string(),"replay_us":replay_us.to_string(),
        "inputs_per_second_floor":(total as u128*1_000_000/process_us.max(1)).to_string(),
        "apply_latency_p50_us":latencies[latencies.len()/2].to_string(),"apply_latency_p95_us":latencies[latencies.len()*95/100].to_string(),
        "retained_archive_bytes":runtimes.iter().map(|r|r.archive().len()).sum::<usize>(),
        "all_replays_equal":true,"live_lag_measured":false,"capacity_claim":false})
        )?
    );
    Ok(())
}
