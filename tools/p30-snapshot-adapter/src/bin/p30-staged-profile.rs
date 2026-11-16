use std::io::Read;
fn main() {
    let result = (|| -> anyhow::Result<serde_json::Value> {
        let mut bytes = Vec::new();
        std::io::stdin().take(8193).read_to_end(&mut bytes)?;
        anyhow::ensure!(bytes.len() <= 8192, "profile_limit");
        let profile = serde_json::from_slice(&bytes)?;
        Ok(
            setl8_p30_snapshot_adapter::staged_serving::DisabledProducer::new(profile)?
                .startup_contract(),
        )
    })();
    match result {
        Ok(v) => println!("{}", serde_json::to_string(&v).expect("json")),
        Err(e) => {
            eprintln!("staged_profile_refused: {e}");
            std::process::exit(1);
        }
    }
}
