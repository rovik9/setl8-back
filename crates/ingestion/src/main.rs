use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use setl8_ingestion::{normalize_pending, operations, report, runner, supervisor};
use setl8_storage::Store;
fn arg(args: &[String], n: usize) -> Result<&str> {
    args.get(n)
        .map(String::as_str)
        .context("missing command argument; see docs/OPERATIONS.md")
}
fn number(args: &[String], n: usize, default: i64) -> Result<i64> {
    args.get(n)
        .map(|s| s.parse())
        .transpose()
        .map(|v| v.unwrap_or(default))
        .map_err(Into::into)
}
#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("help");
    if matches!(command, "help" | "--help" | "-h") {
        println!("setl8-ingestion: defaults | migrate | supervise RUN STREAM [CONFIG] | stop RUN | status RUN | metrics RUN | runs [AFTER LIMIT] | streams [AFTER LIMIT] | events RUN [AFTER LIMIT] | local-events RUN [BYTE_OFFSET LIMIT] | review NETWORK [SLOT INDEX LIMIT] | reconciliation NETWORK [AFTER LIMIT] | archives [AFTER LIMIT] | report STREAM | disk | growth BEFORE AFTER | export STREAM DIRECTORY | verify DIRECTORY [MANIFEST_SHA256] | verify-db | http-once [STREAM] | http-record STREAM SECONDS INTERVAL_MS | ws-record STREAM SECONDS | normalize STREAM | measure STREAM. See docs/OPERATIONS.md.");
        return Ok(());
    }
    if command == "defaults" {
        println!(
            "{}",
            serde_json::to_string_pretty(&supervisor::Config::default())?
        );
        return Ok(());
    }
    if command == "local-events" {
        println!(
            "{}",
            serde_json::to_string_pretty(&operations::local_events(
                arg(&args, 1)?,
                u64::try_from(number(&args, 2, 0)?)?,
                number(&args, 3, 50)?
            )?)?
        );
        return Ok(());
    }
    if command == "verify" {
        let directory = arg(&args, 1)?;
        let result = setl8_observation::export::verify(
            std::path::Path::new(directory),
            args.get(2).map(String::as_str),
        );
        let mut tracked = false;
        if let Ok(url) = std::env::var("SETL8_DATABASE_URL") {
            if url == "postgresql://127.0.0.1:55438/setl8_back_local" {
                if let Ok(store) = Store::connect(&url).await {
                    let (stream, state, hash) = match &result {
                        Ok(v) => (
                            v["stream"].as_str().unwrap_or("unknown"),
                            "complete",
                            v["manifest_sha256"].as_str(),
                        ),
                        Err(_) => ("unknown", "failed", None),
                    };
                    tracked=sqlx::query("INSERT INTO archive_operations(stream,operation,path,state,manifest_sha256,error_code) VALUES($1,'verify',$2,$3,$4,$5)").bind(stream).bind(directory).bind(state).bind(hash).bind(if state=="failed"{Some("invalid_or_incomplete_archive")}else{None}).execute(store.pool()).await.is_ok();
                }
            }
        }
        let mut value = result?;
        value["operation_recorded_in_database"] = json!(tracked);
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    if command == "growth" {
        let read = |n| -> Result<Value> {
            let path = arg(&args, n)?;
            ensure!(
                std::fs::metadata(path)?.len() < 1024 * 1024,
                "snapshot size"
            );
            Ok(serde_json::from_slice(&std::fs::read(path)?)?)
        };
        let a = read(1)?;
        let b = read(2)?;
        let delta = b["database_bytes"]
            .as_str()
            .context("database_bytes")?
            .parse::<i128>()?
            - a["database_bytes"]
                .as_str()
                .context("database_bytes")?
                .parse::<i128>()?;
        println!(
            "{}",
            json!({"database_growth_bytes":delta.to_string(),"from_ns":a["recorded_ns"],"to_ns":b["recorded_ns"],"scope":"observed physical database size difference; no retention or capacity policy"})
        );
        return Ok(());
    }
    let url =
        std::env::var("SETL8_DATABASE_URL").context("dedicated SETL8_DATABASE_URL required")?;
    let restore = command == "verify-db"
        && url
            .strip_prefix("postgresql://127.0.0.1:55438/setl8_back_restore_")
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit() || c == b'_'));
    ensure!(
        url == "postgresql://127.0.0.1:55438/setl8_back_local" || restore,
        "dedicated local database required; restore databases support verify-db only"
    );
    let store = match Store::connect(&url).await {
        Ok(s) => s,
        Err(e) => {
            if command == "status" || command == "metrics" {
                println!(
                    "{}",
                    json!({"inspector_process_alive":true,"database_reachable":false,"ownership":"unknown","recorder_process_heartbeat":operations::local_heartbeat(arg(&args,1)?),"trading_ready":false})
                );
                return Ok(());
            }
            return Err(e);
        }
    };
    // Inspection never migrates or mutates operational state. Explicit migrate/start does.
    let mut value=match command {
 "migrate"=>{store.migrate().await?;json!({"migrated":true})},
 "supervise"=>{store.migrate().await?;let run=arg(&args,1)?;let stream=arg(&args,2)?;let config:supervisor::Config=if let Some(path)=args.get(3){serde_json::from_slice(&std::fs::read(path)?)?}else{supervisor::Config::default()};let archive=runner::initialize(store,stream).await?;supervisor::run(archive,run,stream,config).await?},
 "stop"=>{let n=sqlx::query("UPDATE recorder_runs SET stop_requested=true WHERE run_id=$1 AND state='running'").bind(arg(&args,1)?).execute(store.pool()).await?;ensure!(n.rows_affected()==1,"no running recording run");json!({"stop_requested":true,"durable_stop_confirmed":false,"note":"inspect run state; an expired process cannot acknowledge a graceful stop"})},
 "status"|"metrics"=>operations::health(&store,arg(&args,1)?).await?,
 "runs"=>operations::runs(&store,args.get(1).map(String::as_str).unwrap_or(""),number(&args,2,50)?).await?,
 "streams"=>operations::streams(&store,args.get(1).map(String::as_str).unwrap_or(""),number(&args,2,50)?).await?,
 "events"=>operations::events(&store,arg(&args,1)?,number(&args,2,0)?,number(&args,3,50)?).await?,
 "review"=>operations::review(&store,arg(&args,1)?,number(&args,2,-1)?,i32::try_from(number(&args,3,-1)?)?,number(&args,4,50)?).await?,
 "reconciliation"=>operations::reconciliation(&store,arg(&args,1)?,number(&args,2,0)?,number(&args,3,50)?).await?,
 "archives"=>operations::archives(&store,number(&args,1,0)?,number(&args,2,50)?).await?,
 "disk"=>operations::disk(&store).await?,
 "report"=>report::measurement(&store,arg(&args,1)?).await?,
 "verify-db"=>report::verify_database(&store).await?,
 "http-once"|"http-record"|"ws-record"|"normalize"|"measure"|"export"=>{
  store.migrate().await?;let stream=args.get(1).map(String::as_str).unwrap_or("launch-recording-v1");
  let archive=if matches!(command,"export"|"normalize"|"measure"){setl8_observation::Archive::new(store)}else{runner::initialize(store,stream).await?};
  match command{
   "http-once"=>{let generation=archive.begin_session(stream,setl8_observation::now_ns()?).await?;runner::collect_http_once(&archive,stream,generation).await?},
   "http-record"=>runner::record_http_for(&archive,stream,arg(&args,2)?.parse()?,arg(&args,3)?.parse()?).await?,
   "ws-record"=>runner::record_ws_for(&archive,stream,arg(&args,2)?.parse()?).await?,
   "normalize"=>json!({"through":normalize_pending(&archive,stream).await?.to_string()}),
   "measure"=>setl8_ingestion::measurements(&archive,stream).await?,
   "export"=>archive.export_stream(stream,std::path::Path::new(arg(&args,2)?)).await?,_=>unreachable!()
  }
 },
 _=>bail!("commands: defaults | migrate | supervise RUN STREAM [CONFIG] | stop RUN | status RUN | runs [AFTER LIMIT] | streams [AFTER LIMIT] | events RUN [AFTER LIMIT] | review NETWORK [SLOT INDEX LIMIT] | reconciliation NETWORK [AFTER LIMIT] | archives [AFTER LIMIT] | report STREAM | disk | growth BEFORE AFTER | export STREAM DIRECTORY | verify DIRECTORY [MANIFEST_SHA256] | verify-db | http-once | http-record | ws-record | normalize | measure"),
 };
    if matches!(
        command,
        "status"
            | "metrics"
            | "runs"
            | "streams"
            | "events"
            | "review"
            | "reconciliation"
            | "archives"
            | "disk"
            | "report"
    ) {
        operations::exact_metadata(&mut value);
    }
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}
