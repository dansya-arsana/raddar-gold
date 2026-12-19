use anyhow::Result;
use chrono::{Datelike, Days, NaiveDate as Date};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub type Points = BTreeMap<Date, f64>;

pub fn points(db: &Connection, key: &str) -> Result<Points> {
    let mut q=db.prepare_cached("SELECT d,value FROM series_points WHERE series_id=? AND typeof(value) IN ('real','integer') ORDER BY d")?;
    let mut result = Points::new();
    let mut rows = q.query([key])?;
    while let Some(row) = rows.next()? {
        let value: f64 = row.get(1)?;
        if value.is_finite() {
            result.insert(row.get(0)?, value);
        }
    }
    Ok(result)
}

pub fn document(db: &Connection, key: &str) -> Result<Value> {
    let raw = db
        .query_row(
            "SELECT payload,updated_at,source FROM docs WHERE key=?",
            [key],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;
    if let Some((text, ts, src)) = raw {
        if let Ok(payload) = serde_json::from_str::<Value>(&text) {
            return Ok(json!({"data":payload,"updated_at":ts,"source":src}));
        }
    }
    Ok(Value::Null)
}

pub fn statuses(db: &Connection) -> Result<Vec<Value>> {
    let mut stmt=db.prepare("SELECT name,last_success,last_error,last_error_at,active_source FROM fetcher_status ORDER BY name")?;
    let mut rows = stmt.query([])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        let s = |i: usize| r.get::<_, Option<String>>(i);
        out.push(json!({"name":s(0)?,"last_success":s(1)?,"last_error":s(2)?,"last_error_at":s(3)?,"active_source":s(4)?}));
    }
    Ok(out)
}

// Decimal formatting rounds the original float without first multiplying by 100.
pub fn round2(x: f64) -> f64 {
    format!("{x:.2}")
        .parse()
        .expect("float formatted as decimal")
}
pub fn pct(v: f64, base: Option<f64>) -> Option<f64> {
    base.filter(|x| *x != 0.)
        .map(|x| round2((v / x - 1.) * 100.))
}

pub fn reference(p: &Points, day: Date, days: u64) -> Option<f64> {
    let cutoff = if days == 0 {
        Date::from_ymd_opt(day.year() - 1, 12, 31)?
    } else {
        day.checked_sub_days(Days::new(days))?
    };
    p.range(..=cutoff).next_back().map(|(_, v)| *v)
}

pub fn transform(p: Points, kind: &str) -> Result<Points> {
    if kind == "none" {
        return Ok(p);
    }
    let mut prev = None;
    let mut out = Points::new();
    for (&d, &v) in &p {
        let x = match kind {
            "diff" => prev.map(|b| round2(v - b)),
            "pct_prev" => pct(v, prev),
            "yoy" => pct(
                v,
                d.with_year(d.year() - 1).and_then(|y| p.get(&y).copied()),
            ),
            _ => anyhow::bail!("invalid transform"),
        };
        if let Some(x) = x {
            out.insert(d, x);
        }
        prev = Some(v);
    }
    Ok(out)
}
pub fn bands(p: Points) -> Value {
    let mut runs = Vec::new();
    let mut start = None;
    for (&d, &v) in &p {
        if v == 1. {
            start.get_or_insert(d);
        } else if let Some(a) = start.take() {
            runs.push((a, d));
        }
    }
    if let (Some(a), Some((&d, _))) = (start, p.last_key_value()) {
        runs.push((a, d));
    }
    json!({"bands":runs})
}
