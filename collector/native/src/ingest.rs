//! Offline fixtures. Provider parsers receive response bodies, never URLs or credentials.
use crate::{
    catalog::{list, Catalog},
    store::{document, Points},
    writer::*,
};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::Connection;
use serde_json::{json, Map, Value as V};

fn instant(x: &V) -> Result<DateTime<Utc>> {
    DateTime::from_timestamp(x.as_i64().context("timestamp missing")?, 0)
        .context("timestamp invalid")
}

pub fn yahoo(chart: &V) -> Result<(Points, V)> {
    let result = &chart["chart"]["result"][0];
    let mut closes = Points::new();
    for (t, x) in list(&result["timestamp"])
        .iter()
        .zip(list(&result["indicators"]["quote"][0]["close"]))
    {
        if !x.is_null() {
            closes.insert(instant(t)?.date_naive(), number(x)?);
        }
    }
    let (d, v) = closes.last_key_value().context("no usable closes")?;
    let meta = &result["meta"];
    let last = if meta["regularMarketPrice"].is_null() {
        *v
    } else {
        number(&meta["regularMarketPrice"])?
    };
    let stamp = &meta["regularMarketTime"];
    let ts = if stamp.is_null() || stamp == 0 {
        format!("{d}T00:00:00Z")
    } else {
        instant(stamp)?.to_rfc3339_opts(SecondsFormat::Secs, true)
    };
    Ok((
        closes,
        json!({"last":last,"ts":ts,"source":"yahoo","delayed":true}),
    ))
}

pub fn fred(body: &V) -> Result<Points> {
    let mut out = Points::new();
    for obs in body["observations"]
        .as_array()
        .context("observations missing")?
    {
        if obs["value"] != "." {
            out.insert(
                obs["date"].as_str().context("date missing")?.parse()?,
                number(&obs["value"])?,
            );
        }
    }
    Ok(out)
}

pub fn ratio(a: &Points, b: &Points) -> Result<Points> {
    let mut out = Points::new();
    for (d, num) in a {
        if let Some(den) = b.get(d).filter(|x| **x != 0.) {
            out.insert(*d, format!("{:.4}", num / den).parse()?);
        }
    }
    Ok(out)
}

pub(crate) fn quotes(db: &Connection, cat: &Catalog, job: &str, data: &V, ts: &str) -> Result<()> {
    let (key, prefix) = match job {
        "equity" => ("equity_quotes", "idx:"),
        "fx" => ("fx_quotes", "fx:"),
        "sectors" => ("sector_quotes", "sec:"),
        _ => anyhow::bail!("invalid quote job"),
    };
    let prev = document(db, key)?;
    let mut rows = Map::new();
    let mut count = 0;
    for (id, s) in &cat.series {
        if !s.key.starts_with(prefix) {
            continue;
        }
        if let Ok((p, q)) = yahoo(&data[id]) {
            upsert(db, &s.key, &p, None)?;
            rows.insert(id.clone(), q);
            count += 1;
        } else if let Some(q) = prev["data"].get(id) {
            rows.insert(id.clone(), q.clone());
        }
    }
    ensure!(count > 0, "all quote symbols failed");
    put(db, key, &V::Object(rows), "yahoo", ts)
}

fn decode(v: &V) -> Result<Points> {
    if v.get("observations").is_some() {
        return fred(v);
    }
    if let Some(pair) = v.get("yahoo_ratio") {
        return ratio(&yahoo(&pair[0])?.0, &yahoo(&pair[1])?.0);
    }
    let mut p = Points::new();
    for row in v.as_array().context("expected point rows")? {
        p.insert(
            row[0].as_str().context("expected ISO date")?.parse()?,
            number(&row[1])?,
        );
    }
    Ok(p)
}

fn apply(db: &Connection, cat: &Catalog, job: &str, body: &V, ts: &str) -> Result<String> {
    if let Some(data) = body.get("yahoo") {
        quotes(db, cat, job, data, ts)?;
        return Ok("yahoo".into());
    }
    let source = body["source"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("expected source")?;
    let mut count = 0;
    for (key, rows) in body["points"].as_object().into_iter().flatten() {
        let s = cat
            .series
            .values()
            .find(|s| s.key == *key)
            .context("unconfigured series")?;
        let limits = list(&cat.cfg["cycle_series"])
            .iter()
            .find(|x| x["id"].as_str() == s.key.strip_prefix("cycle:"))
            .map(|x| &x["valid_range"])
            .filter(|v| !v.is_null());
        let range = match limits {
            Some(v) => Some((number(&v[0])?, number(&v[1])?)),
            None => None,
        };
        upsert(db, key, &decode(rows)?, range)?;
        count += 1;
    }
    for (key, v) in body["docs"].as_object().into_iter().flatten() {
        ensure!(v.is_object(), "expected document object");
        put(db, key, v, source, ts)?;
        count += 1;
    }
    ensure!(count > 0, "empty replay batch");
    Ok(source.into())
}

/// One transaction per fixture. Failed batches retain the previous data and success timestamp.
pub fn run(db: &mut Connection, cat: &Catalog, job: &str, body: &V, ts: &str) -> Result<bool> {
    let tx = db.transaction()?;
    match apply(&tx, cat, job, body, ts) {
        Ok(source) => {
            success(&tx, job, ts, &source)?;
            tx.commit()?;
            Ok(true)
        }
        Err(e) => {
            tx.rollback()?;
            failure(db, job, ts, &e.to_string())?;
            Ok(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{points, statuses};
    #[test]
    fn atomic_failure_and_recovery() -> Result<()> {
        let cat = Catalog::load(include_str!("../../../config.yaml"))?;
        let mut db = Connection::open_in_memory()?;
        super::super::writer::init(&db)?;
        let ok = json!({"source":"fred","points":{"macro:us-cpi-yoy":{"observations":[{"date":"2024-01-01","value":"2.5"},{"date":"2024-02-01","value":"."}]}}});
        let bad = json!({"source":"fred","points":{"macro:us-cpi-yoy":[["2024-01-01",99]],"unknown":[] }});
        assert!(run(&mut db, &cat, "macro_history", &ok, "a")?);
        assert!(!run(&mut db, &cat, "macro_history", &bad, "b")?);
        let data = points(&db, "macro:us-cpi-yoy")?;
        assert_eq!(data.len(), 1);
        assert_eq!(data.first_key_value().unwrap().1, &2.5);
        assert_eq!(statuses(&db)?[0]["last_success"], "a");
        assert!(run(&mut db, &cat, "macro_history", &ok, "c")?);
        let status = &statuses(&db)?[0];
        assert_eq!(status["last_error_at"], "b");
        assert_eq!(status["last_success"], "c");
        Ok(())
    }
    #[test]
    fn quote_carry_forward() -> Result<()> {
        let cat = Catalog::load(include_str!("../../../config.yaml"))?;
        let mut db = Connection::open_in_memory()?;
        super::super::writer::init(&db)?;
        let chart = json!({"chart":{"result":[{"timestamp":[86400,0,172800],"indicators":{"quote":[{"close":[3,1,null]}]}}]}});
        let a = json!({"yahoo":{"SPX":chart}});
        let b = json!({"yahoo":{"DJI":chart,"SPX":null}});
        assert!(run(&mut db, &cat, "equity", &a, "a")?);
        assert!(run(&mut db, &cat, "equity", &b, "b")?);
        assert!(!run(&mut db, &cat, "equity", &json!({"yahoo":{}}), "c")?);
        let doc = document(&db, "equity_quotes")?;
        assert_eq!(doc["updated_at"], "b");
        assert_eq!(doc["data"]["SPX"]["last"], 3.);
        assert_eq!(doc["data"]["DJI"]["ts"], "1970-01-02T00:00:00Z");
        Ok(())
    }
}
