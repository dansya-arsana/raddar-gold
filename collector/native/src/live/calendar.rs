use super::*;
use chrono::Months;
fn period(t: &str) -> Result<Date> {
    if let Some((y, q)) = t.split_once("-Q") {
        let q = q.parse::<u32>()?;
        ensure!((1..=4).contains(&q), "quarter");
        return Date::from_ymd_opt(y.parse()?, 3 * q - 2, 1).context("quarter");
    }
    Ok(if t.len() == 4 {
        format!("{t}-01-01")
    } else {
        format!("{t}-01")
    }
    .parse()?)
}
fn euro(body: V) -> Result<Points> {
    let ids = array(&body["id"])?;
    let sizes = array(&body["size"])?;
    ensure!(
        ids.len() == sizes.len()
            && ids.iter().any(|k| k == "time")
            && ids.iter().zip(sizes).all(|(k, v)| k == "time" || v == 1),
        "ambiguous series"
    );
    let index = &body["dimension"]["time"]["category"]["index"];
    let mut periods = HashMap::new();
    for (i, k) in list(index).iter().enumerate() {
        periods.insert(i, period(s(k))?);
    }
    for (k, v) in index.as_object().into_iter().flatten() {
        periods.insert(v.as_u64().context("index")? as usize, period(k)?);
    }
    let mut p = Points::new();
    for (i, d) in periods {
        let v = if body["value"].is_array() {
            &body["value"][i]
        } else {
            &body["value"][i.to_string()]
        };
        if !v.is_null() {
            p.insert(d, number(v)?);
        }
    }
    Ok(p)
}
fn compute(p: &Points, r: &V, d: Date) -> Option<f64> {
    let lag = u32::try_from(r["lag"].as_u64().unwrap_or(1)).ok()?;
    if r["freq"] == "d" {
        return p
            .range(d.checked_add_days(chrono::Days::new(lag.into()))?..)
            .next()
            .map(|(_, v)| *v);
    }
    let step = if r["freq"] == "q" { 3 } else { 1 };
    let latest = d.with_day(1)?.with_month0(d.month0() / step * step)?;
    let start = latest.checked_sub_months(Months::new(lag.checked_mul(step)?))?;
    let (&day, &v) = p.range(start..=latest).next_back()?;
    let base = match s(&r["calc"]) {
        "pct_yoy" => *p.get(&day.checked_sub_months(Months::new(12))?)?,
        "diff_k" => return Some(v - p.range(..day).next_back()?.1),
        "pct_prev" => *p.range(..day).next_back()?.1,
        _ => return Some(v),
    };
    (base != 0.).then(|| (v / base - 1.) * 100.)
}
fn matched<'a>(rules: &'a V, country: &V, title: &str) -> Option<&'a V> {
    let name = title.to_lowercase();
    list(rules).iter().find(|r| {
        r["country"] == *country
            && name.contains(&s(&r["match"]).to_lowercase())
            && !list(&r["exclude"])
                .iter()
                .any(|x| name.contains(&s(x).to_lowercase()))
    })
}
fn time(r: &V) -> Option<DateTime<chrono::FixedOffset>> {
    DateTime::parse_from_rfc3339(s(&r["time"])).ok()
}
fn present(v: &V) -> bool {
    !v.is_null() && v != "" && v != 0 && v != false
}
impl Run<'_> {
    pub(super) fn calendar(&self) -> Result<String> {
        let src = "forexfactory";
        let cal = document(self.db, "macro_calendar")?;
        let hist = document(self.db, "macro_history")?;
        let today = list(&cal["data"]["releases"])
            .iter()
            .filter_map(time)
            .any(|t| t.date_naive() == self.now.date_naive());
        if !hist["data"].is_null() {
            if let Ok(last) = s(&cal["updated_at"]).parse::<DateTime<Utc>>() {
                if self.now - last <= Duration::seconds(if today { 3300 } else { 21600 }) {
                    return Ok(src.into());
                }
            }
        }
        let body = self.h.get(required(&self.c["calendar_url"])?, &[])?;
        let mut releases = vec![];
        let mut rows = list(&hist["data"]["releases"]).to_vec();
        for e in array(&body)? {
            if !matches!(s(&e["country"]), "USD" | "EUR")
                || e["impact"] != "High"
                || !e["date"].is_string()
            {
                continue;
            }
            let Some(title) = e["title"].as_str() else {
                continue;
            };
            let id = matched(&self.c["calendar_map"], &e["country"], title).map(|m| &m["series"]);
            let field = |k: &str| present(&e[k]).then_some(&e[k]);
            let mut row = json!({
                "name": title,
                "country": e["country"],
                "time": e["date"],
                "impact": "High",
                "previous": field("previous"),
                "consensus": field("forecast"),
                "actual": field("actual"),
                "series_id": id
            });
            releases.push(row.clone());
            if let Some(old) = rows
                .iter_mut()
                .find(|x| ["country", "name", "time"].iter().all(|&k| x[k] == row[k]))
            {
                if !present(&row["actual"]) && present(&old["actual"]) {
                    for k in ["actual", "actual_value", "actual_source", "actual_at"] {
                        if let Some(v) = old.get(k) {
                            row[k] = v.clone()
                        }
                    }
                }
                *old = row;
            } else {
                rows.push(row)
            }
        }
        rows.retain(|r| time(r).is_some_and(|t| t >= self.now - Duration::days(30)));
        rows.sort_by_key(time);
        let tx = self.db.unchecked_transaction()?;
        self.save("macro_calendar", json!({"releases":releases}), src)?;
        self.save("macro_history", json!({"releases":rows}), src)?;
        tx.commit()?;
        Ok(src.into())
    }
    fn recent(&self, kind: &str, id: &str, freq: &str) -> Result<Points> {
        let d = self.now.date_naive().with_day(1).unwrap() - Months::new(18);
        if kind == "fred" {
            return self.h.fred(id, Some(d.to_string()));
        }
        let sep = if id.contains('?') { "&" } else { "?" };
        let since = if freq == "q" {
            format!("{}-Q{}", d.year(), d.month0() / 3 + 1)
        } else {
            d.format("%Y-%m").to_string()
        };
        euro(self.h.get(&format!("https://ec.europa.eu/eurostat/api/dissemination/statistics/1.0/data/{id}{sep}sinceTimePeriod={since}&format=JSON&lang=EN"),&[])?)
    }
    pub(super) fn actuals(&self) -> Result<String> {
        let hist = document(self.db, "macro_history")?;
        let mut rows = list(&hist["data"]["releases"]).to_vec();
        let mut cache = HashMap::new();
        let mut changed = false;
        for x in &mut rows {
            let Some(t) = time(x) else { continue };
            if t > self.now || present(&x["actual"]) {
                continue;
            }
            let Some(r) = matched(&self.c["actuals"], &x["country"], s(&x["name"])) else {
                continue;
            };
            let kind = if r["fred"].is_string() {
                "fred"
            } else {
                "eurostat"
            };
            let id = required(&r[kind])?;
            let freq = r["freq"].as_str().unwrap_or("m");
            let points = cache
                .entry((kind, id, freq))
                .or_insert_with(|| self.recent(kind, id, freq).ok());
            let Some(v) = points
                .as_ref()
                .and_then(|p| compute(p, r, t.date_naive()))
                .filter(|v| v.is_finite())
            else {
                continue;
            };
            let out = match s(&r["fmt"]) {
                "k" => format!("{v:.0}K"),
                "pct2" => format!("{v:.2}%"),
                _ => format!("{v:.1}%"),
            };
            x["actual"] = json!(match out.as_str() {
                "-0K" | "-0.00%" | "-0.0%" => &out[1..],
                _ => &out,
            });
            x["actual_value"] = json!(format!("{v:.3}").parse::<f64>()?);
            x["actual_source"] = json!(kind);
            x["actual_at"] = json!(iso(self.now));
            changed = true;
        }
        if changed {
            self.save(
                "macro_history",
                json!({"releases":rows}),
                required(&hist["source"])?,
            )?;
        }
        Ok("fred+eurostat".into())
    }
    pub(super) fn news(&self) -> Result<String> {
        let mut items = vec![];
        for feed in list(&self.c["feeds"]) {
            let Ok(bytes) = self.h.raw(required(&feed["url"])?, &[]) else {
                continue;
            };
            let Ok(f) = feed_rs::parser::parse(bytes.as_slice()) else {
                continue;
            };
            for entry in f.entries {
                let Some(title) = entry.title.filter(|t| !t.content.is_empty()) else {
                    continue;
                };
                let Some(link) = entry.links.iter().find(|l| {
                    !l.href.is_empty() && l.rel.as_deref().is_none_or(|x| x == "alternate")
                }) else {
                    continue;
                };
                let t = entry
                    .published
                    .or(entry.updated)
                    .and_then(|z| DateTime::from_timestamp(z.timestamp().as_second(), 0))
                    .unwrap_or(self.now);
                items.push(json!({
                    "feed": feed["name"],
                    "source": "rss",
                    "headline": title.content,
                    "url": link.href,
                    "published_at": iso(t)
                }));
            }
        }
        ensure!(!items.is_empty(), "all news feeds failed");
        items.sort_by(|a, b| s(&b["published_at"]).cmp(s(&a["published_at"])));
        let mut seen = HashSet::new();
        items.retain(|x| {
            seen.insert(
                s(&x["headline"])
                    .to_lowercase()
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == ' ')
                    .collect::<String>()
                    .trim()
                    .to_owned(),
            )
        });
        items.truncate(self.c["max_news"].as_u64().unwrap_or(15) as usize);
        self.save("news", json!({"items":items}), "rss")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_and_missing_base() -> Result<()> {
        let day = "2026-02-10".parse()?;
        let mut p = Points::from([("2025-01-01".parse()?, 100.), ("2026-01-01".parse()?, 110.)]);
        assert_eq!(compute(&p, &json!({"calc":"diff_k"}), day), Some(10.));
        assert!((compute(&p, &json!({"calc":"pct_yoy"}), day).unwrap() - 10.).abs() < 1e-9);
        assert_eq!(compute(&p, &json!({"freq":"d"}), day), None);
        p.insert("2026-02-12".parse()?, 4.5);
        assert_eq!(compute(&p, &json!({"freq":"d"}), day), Some(4.5));
        p.insert("2025-01-01".parse()?, 0.);
        assert_eq!(compute(&p, &json!({"calc":"pct_prev"}), day), None);
        assert_eq!(compute(&p, &json!({}), "2026-06-01".parse()?), None);
        Ok(())
    }
    #[test]
    fn eurostat_dimension_guard() -> Result<()> {
        let mut v: V = serde_json::from_str(include_str!(
            "../../../tests/fixtures/eurostat_hicp_total.json"
        ))?;
        assert_eq!(euro(v.clone())?.len(), 4);
        v["size"][0] = json!(2);
        assert!(euro(v).is_err());
        Ok(())
    }
}
