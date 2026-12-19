use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::collections::HashMap;

pub fn optional_days(id: &str) -> Option<i64> {
    match id {
        "aaii-spread" => Some(7),
        "cot-gold" | "cot-silver" | "cot-usd" | "cot-gbp" | "cot-crude" | "cot-vix" => Some(4),
        _ => None,
    }
}
pub struct Series {
    pub key: String,
    pub name: String,
    pub unit: String,
    pub transform: String,
}
pub struct Catalog {
    pub series: HashMap<String, Series>,
    pub cfg: Value,
}
pub fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .with_context(|| format!("missing config field {k}"))
}
impl Catalog {
    pub fn load(text: &str) -> Result<Self> {
        let cfg: Value = serde_yaml_ng::from_str(text)?;
        ensure!(cfg["indexes"].is_array(), "missing indexes");
        for r in list(&cfg["actuals"]) {
            ensure!(
                r["fred"].is_string() ^ r["eurostat"].is_string(),
                "actuals source"
            );
            ensure!(
                matches!(field(r, "country")?, "USD" | "EUR") && !field(r, "match")?.is_empty(),
                "actuals match"
            );
            ensure!(r.get("lag").is_none_or(Value::is_u64), "actuals lag");
            ensure!(
                r["exclude"].is_null()
                    || r["exclude"].is_array()
                        && list(&r["exclude"])
                            .iter()
                            .all(|x| x.as_str().is_some_and(|v| !v.is_empty())),
                "actuals exclude"
            );
            for (k, allowed) in [
                ("calc", &["level", "pct_prev", "pct_yoy", "diff_k"][..]),
                ("fmt", &["pct1", "pct2", "k"]),
                ("freq", &["m", "q", "d"]),
            ] {
                if r.get(k).is_some() {
                    ensure!(allowed.contains(&field(r, k)?), "actuals {k}")
                }
            }
        }
        let mut series = HashMap::new();
        let mut add =
            |id: &str, prefix: &str, name: &str, unit: &str, transform: &str| -> Result<()> {
                let key = format!(
                    "{prefix}:{}",
                    if prefix == "cb" {
                        &id[..id.len() - 2]
                    } else {
                        id
                    }
                );
                let s = Series {
                    key,
                    name: name.into(),
                    unit: unit.into(),
                    transform: transform.into(),
                };
                ensure!(
                    series.insert(id.to_string(), s).is_none(),
                    "duplicate series id {id}"
                );
                Ok(())
            };
        for (key, prefix) in [("series", "macro"), ("cycle_series", "cycle")] {
            for s in list(&cfg[key]) {
                add(
                    field(s, "id")?,
                    prefix,
                    field(s, "name")?,
                    field(s, "unit")?,
                    s["transform"].as_str().unwrap_or("none"),
                )?;
            }
        }
        for (key, prefix) in [("indexes", "idx"), ("fx", "fx")] {
            for s in list(&cfg[key]) {
                add(field(s, "symbol")?, prefix, field(s, "name")?, "px", "none")?;
            }
        }
        for g in list(&cfg["sectors"]) {
            for s in list(&g["rows"]) {
                add(field(s, "symbol")?, "sec", field(s, "name")?, "px", "none")?;
            }
        }
        for b in list(&cfg["bonds"]) {
            let c = field(b, "country")?;
            let t = field(b, "tenor")?;
            add(
                &format!("{c}{t}"),
                "yield",
                &format!("{c} {t} yield"),
                "%",
                "none",
            )?;
        }
        for b in list(&cfg["cb_rates"]) {
            add(
                &format!("{}CB", field(b, "country")?),
                "cb",
                field(b, "label")?,
                "%",
                "none",
            )?;
        }
        let refs = &cfg["refs"];
        for a in list(&refs["aave"]) {
            let c = field(a, "chain")?;
            let s = field(a, "symbol")?;
            for (kind, label) in [("supply", "SUP"), ("borrow", "BOR")] {
                add(
                    &format!("aave-{c}-{s}-{kind}").to_lowercase(),
                    "ref",
                    &format!("AAVE {s} {c} {label}"),
                    "%",
                    "none",
                )?;
            }
        }
        for p in list(&refs["pendle"]) {
            for kind in ["implied", "underlying"] {
                add(
                    field(p, &format!("{kind}_id"))?,
                    "ref",
                    field(p, &format!("{kind}_label"))?,
                    "%",
                    "none",
                )?;
            }
        }
        for f in list(&refs["funding"]) {
            add(field(f, "id")?, "ref", field(f, "label")?, "%", "none")?;
        }
        Ok(Self { cfg, series })
    }
}
