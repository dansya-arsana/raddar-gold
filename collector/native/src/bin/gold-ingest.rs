//! Replay only. Always create a fresh file, never reuse a live SQLite database.
use anyhow::{ensure, Context, Result};
use chrono::{SecondsFormat, Utc};
use gold_reader::{catalog::Catalog, ingest, scheduler, writer};
use rusqlite::Connection;
use serde_json::Value;
use std::{
    fs, thread,
    time::{Duration, Instant},
};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .context("usage: gold-ingest CONFIG.yaml NEW.db FIXTURE.json [--watch]")?;
    let output = args.next().context("new database path required")?;
    let input = args.next().context("JSON fixture required")?;
    let watch = match args.next().as_deref() {
        None => false,
        Some("--watch") => true,
        _ => anyhow::bail!("expected --watch"),
    };
    let cat = Catalog::load(&fs::read_to_string(path)?)?;
    let mut jobs = scheduler::jobs(&cat.cfg)?;
    let names: Vec<_> = jobs.iter().map(|j| j.name).collect();
    let load = || -> Result<Value> {
        let data: Value = serde_json::from_slice(&fs::read(&input)?)?;
        ensure!(data.as_object().is_some_and(|m|!m.is_empty() && m.keys().all(|key|names.contains(&key.as_str()))),"expected configured job names");
        Ok(data)
    };
    let mut data = load()?;
    fs::File::create_new(&output)?;
    let _lease = writer::lease(&output)?;
    let mut db = Connection::open_with_flags(output, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    writer::init(&db)?;
    let start = Instant::now();
    loop {
        let elapsed = start.elapsed().as_secs();
        let mut errors = 0;
        for j in &mut jobs {
            if !j.due(elapsed) {
                continue;
            }
            let Some(body) = data.get(j.name) else {
                continue;
            };
            let ts = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true);
            if !ingest::run(&mut db, &cat, j.name, body, &ts)? {
                eprintln!("{} failed, see fetcher_status", j.name);
                errors += 1;
            }
        }
        if !watch {
            ensure!(errors == 0, "{errors} failed batches");
            break;
        }
        thread::sleep(Duration::from_secs(1));
        data = load()?;
    }
    Ok(())
}
