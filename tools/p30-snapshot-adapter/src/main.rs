use std::io::{Read, Write};
fn main() {
    let result = (|| -> anyhow::Result<serde_json::Value> {
        let mut bytes = Vec::new();
        std::io::stdin()
            .take((setl8_p30_snapshot_adapter::MAX_INPUT + 1) as u64)
            .read_to_end(&mut bytes)?;
        anyhow::ensure!(
            bytes.len() <= setl8_p30_snapshot_adapter::MAX_INPUT,
            "snapshot_input_limit"
        );
        let request: setl8_p30_snapshot_adapter::SnapshotRequest = serde_json::from_slice(&bytes)?;
        setl8_p30_snapshot_adapter::decode_and_quote(&request)
    })();
    match result {
        Ok(value) => {
            let bytes = serde_json::to_vec(&value).expect("bounded JSON");
            if bytes.len() > 65_536 {
                eprintln!("snapshot_output_limit");
                std::process::exit(1);
            }
            std::io::stdout().write_all(&bytes).expect("stdout");
        }
        Err(_) => {
            eprintln!("snapshot_unavailable: invalid or unsupported supplied evidence; no chain admission performed");
            std::process::exit(1);
        }
    }
}
