use anyhow::{bail, ensure, Result};
use setl8_gateway::purchase::observed;
use setl8_storage::Store;
pub async fn command(args: &[String]) -> Result<()> {
    ensure!(args.len() == 1, "p30 requires exactly migrate or serve");
    let store = Store::connect(observed::DATABASE).await?;
    observed::guard(&store).await?;
    match args[0].as_str() {
        "migrate" => store.migrate().await?,
        "serve" => setl8_gateway::serve_p30_observed(store).await?,
        _ => bail!("p30 commands: migrate | serve"),
    }
    Ok(())
}
