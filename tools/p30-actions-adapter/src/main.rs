use std::io::{Read, Write};
fn main() {
    let result = (|| -> anyhow::Result<Vec<u8>> {
        let mut b = Vec::new();
        std::io::stdin().take(6291457).read_to_end(&mut b)?;
        anyhow::ensure!(b.len() <= 6291456, "bounded request");
        let value: serde_json::Value = serde_json::from_slice(&b)?;
        let result = if value["operation"] == "verify_programs" {
            setl8_p30_actions_adapter::programs::verify(value)?
        } else if value["operation"] == "verify_post_journal_receipt" {
            anyhow::ensure!(b.len() <= 600000, "journal receipt bound");
            setl8_p30_actions_adapter::receipt::journal(value)?
        } else if value["operation"] == "verify_purchase_origin" {
            anyhow::ensure!(b.len() <= 600000, "origin receipt bound");
            setl8_p30_actions_adapter::verify_origin_receipt(value)?
        } else {
            anyhow::ensure!(b.len() <= 131072, "bounded reader/compiler request");
            let request: setl8_p30_actions_adapter::Request = serde_json::from_value(value)?;
            setl8_p30_actions_adapter::evaluate(&request)?
        };
        let out = serde_json::to_vec(&result)?;
        anyhow::ensure!(out.len() <= 65536, "bounded response");
        Ok(out)
    })();
    match result {
        Ok(out) => std::io::stdout().write_all(&out).expect("stdout"),
        Err(e) => {
            eprintln!("P30 adapter unavailable: {e:#}");
            std::process::exit(1);
        }
    }
}
