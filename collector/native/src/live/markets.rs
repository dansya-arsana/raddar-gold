use super::*;
use calamine::{DataType, Reader, Xls};
fn zapi(v: &V) -> Result<V> {
    let candles = list(&v.get("data").unwrap_or(v)["candles"]);
    let mut closes = vec![];
    let mut latest = None;
    for row in candles {
        if row["close"].is_null() {
            continue;
        }
        let t = row["timestamp"].as_i64().unwrap_or_default();
        if latest.is_none_or(|(stamp, _)| t > stamp) {
            latest = Some((t, &row["close"]));
        }
        if !s(&row["date"]).is_empty() {
            closes.push((
                date(&row["date"])?
                    .and_hms_opt(0, 0, 0)
                    .unwrap()
                    .and_utc()
                    .timestamp(),
                number(&row["close"])?,
            ));
        }
    }
    let (stamp, price) = latest.context("no candles")?;
    let last = number(price)?;
    closes.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let (dates, prices): (Vec<_>, Vec<_>) = closes.into_iter().unzip();
    let out = json!({
        "chart": {"result": [{"timestamp": dates,
        "indicators": {"quote": [{"close": prices}]},
        "meta": {"regularMarketTime": stamp,
        "regularMarketPrice": last}}]}
    });
    ingest::yahoo(&out)?;
    Ok(out)
}
impl Http {
    fn chart(&self, symbol: &str, range: &str) -> Result<V> {
        let url = format!(
            "https://query1.finance.yahoo.com/v8/finance/chart/{}",
            symbol.replace('^', "%5E").replace('=', "%3D")
        );
        if let Ok(v) = self.get(&url, &[("range", range), ("interval", "1d")]) {
            if ingest::yahoo(&v).is_ok() {
                return Ok(v);
            }
        }
        ensure!(
            !self.zapi.is_empty() && self.symbols.contains(symbol),
            "Yahoo unavailable"
        );
        let mut cache = self.cache.lock().unwrap();
        let key = (symbol.to_owned(), range.to_owned());
        if let Some((time, v)) = cache.get(&key) {
            if time.elapsed().as_secs_f64() < self.ttl {
                ensure!(!v.is_null(), "fallback cooling down");
                return Ok(v.clone());
            }
        }
        // Reserve quota even if the provider fails.
        cache.insert(key.clone(), (Instant::now(), V::Null));
        let body = self.request(
            "https://api.zapi.ink/v1/yahoo-finance/historical",
            &[("symbol", symbol), ("interval", "1d"), ("range", range)],
            None,
            true,
        )?;
        let v = zapi(&serde_json::from_slice(&body)?)?;
        cache.insert(key, (Instant::now(), v.clone()));
        Ok(v)
    }
    fn bond(&self, r: &V) -> Result<(Points, &'static str)> {
        if let Some(id) = r["fred"].as_str() {
            return Ok((self.fred(id, None)?, "fred"));
        }
        if let Some(id) = r["bundesbank"].as_str() {
            let bytes = self.raw(
                &format!("https://api.statistiken.bundesbank.de/rest/data/BBSIS/{id}"),
                &[("format", "csv"), ("lastNObservations", "400")],
            )?;
            let p = String::from_utf8_lossy(&bytes)
                .lines()
                .filter_map(|line| {
                    let mut f = line.split(';');
                    Some((
                        f.next()?.trim().parse().ok()?,
                        f.next()?.trim().replace(',', ".").parse().ok()?,
                    ))
                })
                .collect();
            return Ok((p, "bundesbank"));
        }
        let path = required(&r["ecb"])?.replacen('.', "/", 1);
        Ok((
            sdmx(
                &self.raw(
                    &format!("https://data-api.ecb.europa.eu/service/data/{path}"),
                    &[("format", "csvdata"), ("lastNObservations", "400")],
                )?,
                false,
            )?,
            "ecb",
        ))
    }
}
fn sdmx(raw: &[u8], monthly: bool) -> Result<Points> {
    let mut csv = csv::ReaderBuilder::new().flexible(true).from_reader(raw);
    let h = csv.headers()?;
    let d = h
        .iter()
        .position(|x| x == "TIME_PERIOD")
        .context("period")?;
    let v = h.iter().position(|x| x == "OBS_VALUE").context("value")?;
    Ok(csv
        .records()
        .flatten()
        .filter_map(|row| {
            let t = row.get(d)?;
            let day = if monthly {
                format!("{}-01", t.get(..7).unwrap_or(t))
                    .parse()
                    .ok()
                    .or_else(|| format!("{t}-01-01").parse().ok())?
            } else {
                t.parse().ok()?
            };
            Some((day, row.get(v)?.parse().ok()?))
        })
        .collect())
}
fn spread(raw: Vec<u8>) -> Result<Points> {
    let mut book = Xls::new(std::io::Cursor::new(raw))?;
    let sheet = book.worksheet_range_at(0).context("empty workbook")??;
    Ok(sheet
        .rows()
        .filter_map(|r| {
            if !r.first()?.is_datetime() {
                return None;
            }
            let a = r.get(1)?.as_f64()?;
            let b = r.get(3)?.as_f64()?;
            let diff = if a.abs() <= 1.5 && b.abs() <= 1.5 {
                a * 100. - b * 100.
            } else {
                a - b
            };
            Some((
                r[0].as_datetime()?.date(),
                format!("{diff:.2}").parse().ok()?,
            ))
        })
        .collect())
}
impl Run<'_> {
    pub(super) fn quotes(&self, name: &str) -> Result<String> {
        let rows: Vec<_> = if name == "sectors" {
            list(&self.c[name])
                .iter()
                .flat_map(|g| list(&g["rows"]))
                .collect()
        } else {
            list(&self.c[if name == "fx" { "fx" } else { "indexes" }])
                .iter()
                .collect()
        };
        let mut data = json!({});
        for r in rows {
            if let Some(sym) = r["yahoo"].as_str() {
                if let Ok(v) = self.h.chart(sym, "1y") {
                    data[required(&r["symbol"])?] = v
                }
            }
        }
        // Prior quotes are read inside this transaction. Reserve the writer first
        // to avoid a deferred lock upgrade deadlock with another quote job.
        let tx = rusqlite::Transaction::new_unchecked(
            self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        ingest::quotes(&tx, self.cat, name, &data, &iso(self.now))?;
        tx.commit()?;
        Ok("yahoo".into())
    }
    pub(super) fn bonds(&self) -> Result<String> {
        let prev = document(self.db, "bond_quotes")?;
        let mut rows = json!({});
        let mut sources = BTreeSet::new();
        for r in list(&self.c["bonds"])
            .iter()
            .chain(list(&self.c["cb_rates"]))
        {
            let id = format!(
                "{}{}",
                s(&r["country"]),
                r["tenor"].as_str().unwrap_or("CB")
            );
            if let Some(old) = prev["data"].get(&id) {
                rows[&id] = old.clone()
            }
            let Ok((p, src)) = self.h.bond(r) else {
                continue;
            };
            let Some((d, v)) = p.last_key_value() else {
                continue;
            };
            self.points(&self.cat.series[&id].key, &p, None)?;
            let field = if r["tenor"].is_null() {
                "label"
            } else {
                "tenor"
            };
            rows[&id] = json!({"country":r["country"],"yield_pct":v,"ts":format!("{d}T00:00:00Z"),"source":src,(field):r[field]});
            sources.insert(src);
        }
        ensure!(!sources.is_empty(), "all bonds failed");
        self.save(
            "bond_quotes",
            rows,
            &sources.into_iter().collect::<Vec<_>>().join("+"),
        )
    }
    fn series(&self, r: &V) -> Result<Points> {
        let h = self.h;
        if let Some(id) = r["fred"].as_str() {
            return h.fred(id, None);
        }
        if let Some(pair) = r["yahoo_ratio"].as_array() {
            ensure!(pair.len() == 2, "ratio pair");
            let load = |i: usize| -> Result<Points> {
                Ok(ingest::yahoo(&h.chart(required(&pair[i])?, "10y")?)?.0)
            };
            return ingest::ratio(&load(0)?, &load(1)?);
        }
        let mut p = Points::new();
        if let Some(id) = r["dbnomics"].as_str() {
            let body = h.get(
                &format!("https://api.db.nomics.world/v22/series/{id}"),
                &[("observations", "1")],
            )?;
            let doc = &body["series"]["docs"][0];
            for (d, v) in list(&doc["period"]).iter().zip(list(&doc["value"])) {
                if !v.is_null() {
                    let t = required(d)?;
                    p.insert(
                        if t.len() == 7 {
                            format!("{t}-01").parse()?
                        } else {
                            t.parse()?
                        },
                        number(v)?,
                    );
                }
            }
        } else if let Some(id) = r["oecd"].as_str() {
            p = sdmx(
                &h.raw(
                    &format!("https://sdmx.oecd.org/public/rest/data/{id}"),
                    &[("startPeriod", "1990-01"), ("format", "csvfilewithlabels")],
                )?,
                true,
            )?;
        } else if let Some(code) = r["cftc"].as_str() {
            let body=h.get("https://publicreporting.cftc.gov/resource/6dca-aqww.json",&[("cftc_contract_market_code",code),("$select","report_date_as_yyyy_mm_dd,noncomm_positions_long_all,noncomm_positions_short_all"),("$order","report_date_as_yyyy_mm_dd"),("$limit","5000")])?;
            for x in list(&body) {
                if let (Ok(d), Ok(a), Ok(b)) = (
                    date(&x["report_date_as_yyyy_mm_dd"]),
                    number(&x["noncomm_positions_long_all"]),
                    number(&x["noncomm_positions_short_all"]),
                ) {
                    p.insert(d, a - b);
                }
            }
        } else if let Some(name) = r["cboe"].as_str() {
            for i in 0..30 {
                let d = self.now.date_naive() - Duration::days(i);
                if d.weekday().number_from_monday() > 5 {
                    continue;
                }
                if let Ok(v)=h.get(&format!("https://cdn.cboe.com/data/us/options/market_statistics/daily/{d}_daily_options"),&[]){
 if let Some(n)=list(&v["ratios"]).iter().find(|x|x["name"]==name).and_then(|x|number(&x["value"]).ok()){p.insert(d,n);}
 }
            }
        } else if r["aaii"].is_string() {
            p = spread(h.raw("https://www.aaii.com/files/surveys/sentiment.xls", &[])?)?
        }
        ensure!(!p.is_empty(), "empty series");
        Ok(p)
    }
    pub(super) fn history(&self, cycle: bool) -> Result<String> {
        let mut errors = vec![];
        for r in list(&self.c[if cycle { "cycle_series" } else { "series" }]) {
            let id = required(&r["id"])?;
            let range = &r["valid_range"];
            let limits = if range.is_null() {
                None
            } else {
                Some((number(&range[0])?, number(&range[1])?))
            };
            if self
                .series(r)
                .and_then(|p| self.points(&self.cat.series[id].key, &p, limits))
                .is_err()
            {
                errors.push(id)
            }
        }
        ensure!(errors.is_empty(), "series failed: {}", errors.join(", "));
        Ok(if cycle { "cycle" } else { "fred" }.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fallback_separates_latest_tick_from_daily_history() -> Result<()> {
        let chart = zapi(&json!({"candles":[
            {"date":"2025-01-01","close":5,"timestamp":1},
            {"date":"2025-01-01","close":4,"timestamp":2},
            {"close":7,"timestamp":3}
        ]}))?;
        let (p, q) = ingest::yahoo(&chart)?;
        assert_eq!(p.values().copied().collect::<Vec<_>>(), [5.]);
        assert_eq!(q["last"], 7.0);
        assert_eq!(q["ts"], "1970-01-01T00:00:03Z");
        Ok(())
    }
}
