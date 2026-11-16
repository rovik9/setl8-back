//! Bounded process bridge. Public snapshots in, no signer, RPC or broadcast implementation.
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::Value;
use setl8_p30_preparation_candidate::{message, observation, AccountSnapshot, SnapshotRequest};
use std::io::Read;
#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
enum Input {
    Plan {
        wallet: String,
        wallet_profile: Option<AccountSnapshot>,
    },
    Programs {
        accounts: Vec<AccountSnapshot>,
        context_slot: String,
    },
    Snapshot {
        request: SnapshotRequest,
    },
    Message {
        request: message::Input,
    },
}
fn main() {
    let result = (|| -> Result<Value> {
        let mut b = Vec::new();
        std::io::stdin()
            .take(6 * 1024 * 1024 + 1)
            .read_to_end(&mut b)?;
        ensure!(b.len() <= 6 * 1024 * 1024, "input_limit");
        match serde_json::from_slice(&b)? {
            Input::Plan {
                wallet,
                wallet_profile,
            } => observation::plan(&wallet, wallet_profile.as_ref()),
            Input::Programs {
                accounts,
                context_slot,
            } => observation::programs(&accounts, context_slot.parse().context("slot")?),
            Input::Snapshot { request } => {
                setl8_p30_preparation_candidate::decode_and_quote(&request)
            }
            Input::Message { request } => message::build(&request),
        }
    })();
    match result {
        Ok(v) => println!("{}", v),
        Err(e) => {
            eprintln!("candidate_unavailable: {e}");
            std::process::exit(1);
        }
    }
}
