use crate::{
    catalog::{list, Catalog},
    store::*,
};
use anyhow::Result;
use chrono::{DateTime, Datelike, Days, NaiveDate, SecondsFormat, Utc};
use rusqlite::Connection;
use serde_json::{json, Map, Value as V};

fn timestamp(t: &V) -> Option<DateTime<chrono::FixedOffset>> {
    DateTime::parse_from_rfc3339(t.as_str()?).ok()
}
fn asof(t: &V) -> Option<NaiveDate> {
    timestamp(t)
        .map(|d| d.date_naive())
        .or_else(|| t.as_str()?.parse().ok())
}
fn panel(doc: &V, field: &str, data: V) -> V {
    json!({field:data,"updated_at":doc["updated_at"],"source":doc["source"]})
}

fn quotes(db: &Connection, doc: &V, items: &V, prefix: &str) -> Result<V> {
    let mut rows = vec![];
    for item in list(items) {
        let Some(id) = item["symbol"].as_str() else {
            continue;
        };
        let q = &doc["data"][id];
        let (Some(day), Some(last)) = (asof(&q["ts"]), q["last"].as_f64()) else {
            continue;
        };
        if q.get("source").is_none() || q.get("delayed").is_none() {
            continue;
        }
        let p = points(db, &format!("{prefix}:{id}"))?;
        let mut row = json!({"symbol":id,"name":item["name"],"last":q["last"],"source":q["source"],"delayed":q["delayed"],"updated_at":doc["updated_at"]});
        if id == "DXY" {
            row["observed_at"] = q["ts"].clone();
        }
        for (key, days) in [("1d", 1), ("1w", 7), ("ytd", 0), ("1y", 365)] {
            row[format!("chg_{key}")] = json!(pct(last, reference(&p, day, days)));
        }
        rows.push(row);
    }
    Ok(V::Array(rows))
}

fn bp(row: &mut V, p: Points, day: NaiveDate, v: f64) {
    for (key, days) in [("1d", 1), ("1w", 7)] {
        row[format!("chg_{key}_bp")] =
            json!(reference(&p, day, days).map(|b| ((v - b) * 100.).round_ties_even() as i64));
    }
}
fn bonds(db: &Connection) -> Result<V> {
    let doc = document(db, "bond_quotes")?;
    let mut rows = Map::new();
    for (key, q) in doc["data"].as_object().into_iter().flatten() {
        let (Some(c), Some(y)) = (q["country"].as_str(), q["yield_pct"].as_f64()) else {
            continue;
        };
        let r=rows.entry(c).or_insert_with(||json!({"country":c,"cb_pct":null,"cb_label":null,"y3m_pct":null,"y10_pct":null,"chg_1d_bp":null,"chg_1w_bp":null,"updated_at":doc["updated_at"]}));
        if key.ends_with("CB") {
            r["cb_pct"] = json!(y);
            r["cb_label"] = q["label"].clone();
        } else if q["tenor"] == "3M" {
            r["y3m_pct"] = json!(y);
        } else if q["tenor"] == "10Y" {
            if let Some(day) = asof(&q["ts"]) {
                r["y10_pct"] = json!(y);
                bp(r, points(db, &format!("yield:{c}10Y"))?, day, y);
            }
        }
    }
    let valid = rows
        .into_iter()
        .map(|(_, r)| r)
        .filter(|r| {
            ["cb_pct", "y3m_pct", "y10_pct"]
                .iter()
                .any(|k| !r[*k].is_null())
        })
        .collect();
    Ok(panel(&doc, "rows", V::Array(valid)))
}

fn refs(db: &Connection) -> Result<V> {
    let doc = document(db, "rate_refs")?;
    let mut rows = vec![];
    if let Some(day) = asof(&doc["updated_at"]) {
        for q in list(&doc["data"]["rows"]) {
            let (Some(id), Some(label), Some(v)) =
                (q["id"].as_str(), q.get("label"), q["value_pct"].as_f64())
            else {
                continue;
            };
            let mut row = json!({"id":id,"label":label,"value_pct":v,"extra":q["extra"]});
            bp(&mut row, points(db, &format!("ref:{id}"))?, day, v);
            rows.push(row);
        }
    }
    Ok(panel(&doc, "rows", V::Array(rows)))
}

pub(super) fn cycle(db: &Connection, cat: &Catalog, today: NaiveDate) -> Result<V> {
    let status = statuses(db)?
        .into_iter()
        .find(|s| s["name"] == "cycle")
        .unwrap_or_default();
    let failed = status["active_source"]
        .as_str()
        .unwrap_or("")
        .strip_prefix("limited:")
        .unwrap_or("");
    let mut limited = false;
    let mut tabs = vec![];
    for tab in list(&cat.cfg["cycle_tabs"]) {
        let mut panels = vec![];
        for part in list(&tab["panels"]) {
            let mut rows = vec![];
            for item in list(&part["rows"]) {
                let Some(id) = item["series"].as_str() else {
                    continue;
                };
                let Some(s) = cat.series.get(id).filter(|s| s.key.starts_with("cycle:")) else {
                    continue;
                };
                let p = transform(points(db, &s.key)?, &s.transform)?;
                let mut row = json!({"id":id,"name":s.name,"unit":s.unit,"value":null,"chg_1m":null,"chg_1y":null,"overlay":item["overlay"]});
                if let Some((&d, &v)) = p.last_key_value() {
                    row["value"] = json!(v);
                    for (key, days) in [("1m", 30), ("1y", 365)] {
                        row[format!("chg_{key}")] =
                            json!(reference(&p, d, days).map(|b| round2(v - b)));
                    }
                }
                if let Some(days) = gold_reader::catalog::optional_days(id) {
                    let d = p.keys().next_back();
                    let unavailable = failed.split(',').any(|x| x == id)
                        || d.is_none_or(|d| !(0..=days).contains(&(today - *d).num_days()));
                    row["observed_on"] = json!(d);
                    row["status"] = json!(if unavailable { "limited" } else { "ok" });
                    if unavailable {
                        limited = true;
                        for k in ["value", "chg_1m", "chg_1y"] {
                            row[k] = V::Null;
                        }
                    }
                }
                rows.push(row);
            }
            panels.push(json!({"title":part["title"],"rows":rows}));
        }
        tabs.push(json!({"id":tab["id"],"label":tab["label"],"panels":panels}));
    }
    Ok(
        json!({"tabs":tabs,"updated_at":status["last_success"],"source":"cycle","status":if limited{"limited"}else{"ok"}}),
    )
}

fn calendar(db: &Connection, now: DateTime<Utc>) -> Result<V> {
    let doc = document(db, "macro_calendar")?;
    let history = document(db, "macro_history")?;
    let future = list(&doc["data"]["releases"])
        .iter()
        .filter(|r| timestamp(&r["time"]).is_none_or(|t| t >= now))
        .cloned()
        .collect();
    let monday = now.date_naive() - Days::new(now.weekday().num_days_from_monday() as u64);
    let mut past: Vec<_> = list(&history["data"]["releases"])
        .iter()
        .filter_map(|r| Some((timestamp(&r["time"])?, r)))
        .filter(|(t, _)| t.with_timezone(&Utc).date_naive() >= monday && *t < now)
        .collect();
    past.sort_by_key(|(t, _)| *t);
    let mut result = panel(&doc, "releases", V::Array(future));
    result["past"] = V::Array(past.into_iter().map(|(_, r)| r.clone()).collect());
    Ok(result)
}

pub fn dashboard(db: &Connection, cat: &Catalog, now: DateTime<Utc>) -> Result<V> {
    let equity = document(db, "equity_quotes")?;
    let fx = document(db, "fx_quotes")?;
    let sectors = document(db, "sector_quotes")?;
    let mut groups = vec![];
    for group in list(&cat.cfg["sectors"]) {
        groups.push(json!({"title":group["title"],"note":group["note"].as_str().unwrap_or(""),"rows":quotes(db,&sectors,&group["rows"],"sec")?}));
    }
    let mut panels = json!({
    "equity":{"rows":quotes(db,&equity,&cat.cfg["indexes"],"idx")?,"updated_at":equity["updated_at"]},
    "fx":panel(&fx,"rows",quotes(db,&fx,&cat.cfg["fx"],"fx")?),
    "sectors":panel(&sectors,"groups",V::Array(groups)),
    "bonds":bonds(db)?,"refs":refs(db)?,"cycle":cycle(db,cat,now.date_naive())?,"macro":calendar(db,now)?
    });
    for (name, key, field) in [
        ("news", "news", "items"),
        ("defi", "defi_pools", "rows"),
        ("midnight", "midnight_curve", "rows"),
        ("morpho", "morpho_markets", "rows"),
    ] {
        let doc = document(db, key)?;
        panels[name] = panel(&doc, field, V::Array(list(&doc["data"][field]).to_vec()));
    }
    Ok(json!({"panels":panels,"as_of":now.to_rfc3339_opts(SecondsFormat::Micros,true)}))
}
