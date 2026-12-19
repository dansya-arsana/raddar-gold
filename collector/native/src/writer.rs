//! SQLite writes for collector and replay. No write endpoint.
use crate::store::Points;
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection};
use serde_json::Value;

// Keep the advisory lock separate from SQLite's byte-range locks.
pub fn lease(path: &str) -> Result<std::fs::File> {
    use std::os::unix::fs::MetadataExt;
    ensure!(
        !path.is_empty() && !path.starts_with("file:") && path != ":memory:",
        "expected local database path"
    );
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    ensure!(
        file.metadata()?.is_file() && file.metadata()?.nlink() == 1,
        "expected regular database without hard links"
    );
    let mut name = std::fs::canonicalize(path)?.into_os_string();
    name.push(".collector.lock");
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(name)?;
    lock.try_lock().context("collector lock unavailable")?;
    Ok(lock)
}

pub fn init(db: &Connection) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute_batch("
 CREATE TABLE IF NOT EXISTS series_points(series_id TEXT NOT NULL,d TEXT NOT NULL,value REAL NOT NULL,PRIMARY KEY(series_id,d));
 CREATE TABLE IF NOT EXISTS docs(key TEXT PRIMARY KEY,payload TEXT NOT NULL,updated_at TEXT NOT NULL,source TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS fetcher_status(name TEXT PRIMARY KEY,last_success TEXT,last_error TEXT,last_error_at TEXT,active_source TEXT);")?;
    validate(&tx)?;
    tx.commit()?;
    Ok(())
}

pub fn validate(tx: &Connection) -> Result<()> {
    // Current Python schema has no version marker. Verify conflict targets without writing.
    for (table, columns, key) in [
        ("docs", "key,payload,updated_at,source", "key"),
        ("series_points", "series_id,d,value", "series_id,d"),
        (
            "fetcher_status",
            "name,last_success,last_error,last_error_at,active_source",
            "name",
        ),
    ] {
        let mut stmt = tx.prepare(&format!("PRAGMA table_xinfo({table})"))?;
        let mut rows = stmt.query([])?;
        let mut names = Vec::new();
        while let Some(row) = rows.next()? {
            let name: String = row.get(1)?;
            let ty: String = row.get(2)?;
            let required = table == "series_points" || (table == "docs" && name != "key");
            let pk = key.split(',').position(|v| v == name).map_or(0, |i| i + 1);
            ensure!(
                ty.eq_ignore_ascii_case(if name == "value" { "REAL" } else { "TEXT" })
                    && row.get::<_, bool>(3)? == required
                    && row.get::<_, usize>(5)? == pk
                    && row.get::<_, i32>(6)? == 0,
                "incompatible {table}.{name}"
            );
            names.push(name);
        }
        ensure!(names.join(",") == columns, "incompatible {table} columns");
        tx.prepare(&format!("INSERT INTO {table} ({columns}) SELECT {columns} FROM {table} WHERE 0 ON CONFLICT({key}) DO NOTHING"))?;
    }
    ensure!(
        tx.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))? == "ok",
        "SQLite quick_check failed"
    );
    Ok(())
}

pub fn upsert(db: &Connection, id: &str, data: &Points, range: Option<(f64, f64)>) -> Result<()> {
    if let Some((lo, hi)) = range {
        ensure!(lo <= hi, "invalid range");
        db.execute(
            "DELETE FROM series_points WHERE series_id=? AND (value<? OR value>?)",
            params![id, lo, hi],
        )?;
    }
    let mut stmt=db.prepare_cached("INSERT INTO series_points(series_id,d,value) VALUES (?,?,?) ON CONFLICT(series_id,d) DO UPDATE SET value=excluded.value")?;
    for (d, v) in data {
        ensure!(v.is_finite(), "non-finite point");
        if range.is_some_and(|(lo, hi)| *v < lo || *v > hi) {
            continue;
        }
        stmt.execute(params![id, d, v])?;
    }
    Ok(())
}

pub fn put(db: &Connection, key: &str, payload: &Value, source: &str, ts: &str) -> Result<()> {
    db.execute("INSERT INTO docs(key,payload,updated_at,source) VALUES(?,?,?,?) ON CONFLICT(key) DO UPDATE SET payload=excluded.payload,updated_at=excluded.updated_at,source=excluded.source",params![key,payload.to_string(),ts,source])?;
    Ok(())
}

pub fn success(db: &Connection, name: &str, ts: &str, source: &str) -> Result<()> {
    db.execute("INSERT INTO fetcher_status(name,last_success,active_source) VALUES(?,?,?) ON CONFLICT(name) DO UPDATE SET last_success=excluded.last_success,active_source=excluded.active_source",params![name,ts,source])?;
    Ok(())
}

pub fn failure(db: &Connection, name: &str, ts: &str, message: &str) -> Result<()> {
    db.execute("INSERT INTO fetcher_status(name,last_error,last_error_at) VALUES(?,?,?) ON CONFLICT(name) DO UPDATE SET last_error=excluded.last_error,last_error_at=excluded.last_error_at",params![name,message,ts])?;
    Ok(())
}

pub fn number(x: &Value) -> Result<f64> {
    x.as_f64()
        .or_else(|| x.as_str()?.parse().ok())
        .filter(|v| v.is_finite())
        .context("invalid number")
}
