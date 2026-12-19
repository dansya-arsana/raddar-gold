//! Separate from the read API so fetching requires an explicit opt-in.
use anyhow::{ensure, Context, Result};
use gold_reader::{catalog::Catalog, live::Http, scheduler::jobs, writer};
use rusqlite::Connection;
use std::{
    env, fs, thread,
    time::{Duration, Instant},
};
fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    ensure!(
        args.len() >= 3,
        "usage: gold-collector CONFIG DB --migrate | --watch | --mock PORT [JOBS...] | --mock-parallel PORT"
    );
    let cat = Catalog::load(&fs::read_to_string(&args[0])?)?;
    let jobs = jobs(&cat.cfg)?;
    let path = &args[1];
    let port = match args[2].as_str() {
        "--watch" | "--migrate" if args.len() == 3 => None,
        "--mock" | "--mock-parallel" => {
            Some(args.get(3).context("mock port required")?.parse::<u16>()?)
        }
        _ => anyhow::bail!("invalid mode"),
    };
    let _lease = writer::lease(path)?;
    let db = Connection::open(path)?;
    writer::init(&db)?;
    if args[2] == "--migrate" {
        return Ok(());
    }
    let http = Http::new(port)?;
    if args[2] == "--mock" {
        let mut ok = true;
        if args.len() == 4 {
            for job in jobs {
                ok &= http.run(&db, &cat, job.name)?
            }
        } else {
            for name in &args[4..] {
                ensure!(jobs.iter().any(|j| j.name == name), "unknown job");
                ok &= http.run(&db, &cat, name)?
            }
        }
        ensure!(ok, "one or more jobs failed");
        return Ok(());
    }
    drop(db);
    // One blocking thread per cadence, one connection per thread, never a transaction over HTTP.
    // A dead scheduler thread would otherwise leave the rest running indefinitely.
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
        std::process::exit(1);
    }));
    let start = Instant::now();
    let connections = jobs
        .into_iter()
        .map(|job| Ok((job, Connection::open(path)?)))
        .collect::<Result<Vec<_>>>()?;
    let (cat, http) = (&cat, &http);
    let failed = std::sync::atomic::AtomicBool::new(false);
    let failed = &failed;
    thread::scope(|scope| {
        for (mut job, db) in connections {
            scope.spawn(move || loop {
                if job.due(start.elapsed().as_secs()) {
                    let ok = http.run(&db, cat, job.name).unwrap_or_else(|e| {
                        eprintln!("{} storage failure: {e}", job.name);
                        false
                    });
                    if !ok {
                        failed.store(true, std::sync::atomic::Ordering::Relaxed)
                    }
                }
                if port.is_some() {
                    break;
                }
                thread::sleep(Duration::from_secs(1))
            });
        }
    });
    ensure!(
        !failed.load(std::sync::atomic::Ordering::Relaxed),
        "job failure"
    );
    Ok(())
}
