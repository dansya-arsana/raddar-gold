use super::*;
fn pendle(r: &V, version: u8) -> String {
    format!(
        "https://api-v2.pendle.finance/core/v{version}/{}/markets/{}",
        r["chain_id"],
        s(&r["address"]).to_lowercase()
    )
}
fn annual(rate: f64) -> f64 {
    rate * 3. * 365. * 100.
}
impl Run<'_> {
    fn rates(&self, kind: &str, r: &V) -> Result<Vec<(f64, V)>> {
        match kind {
            "aave" => {
                let asset = required(&r["asset"])?.to_lowercase();
                let asset = asset.trim_start_matches("0x");
                let data = format!("0x35ea6a75{asset:0>64}");
                let v = self.h.post(
                    required(&r["rpc"])?,
                    json!({
                        "id": 1,
                        "jsonrpc": "2.0",
                        "method": "eth_call",
                        "params": [{"to": s(&r["pool"]).to_lowercase(),
                        "data": data},"latest"]
                    }),
                )?;
                ensure!(v["error"].is_null(), "rpc");
                let blob = required(&v["result"])?.trim_start_matches("0x");
                [2, 4]
                    .into_iter()
                    .map(|i| {
                        let word = blob.get(i * 64..(i + 1) * 64).context("short data")?;
                        let rate = u128::from_str_radix(word, 16)? as f64 / 1e27 * 100.;
                        ensure!(rate < 1000., "invalid rate");
                        Ok((rate, V::Null))
                    })
                    .collect()
            }
            "pendle" => {
                let v = self.h.get(&pendle(r, 1), &[])?;
                date(&v["expiry"])?;
                Ok(vec![
                    (
                        v["impliedApy"].as_f64().context("implied")? * 100.,
                        json!({"expiry":v["expiry"]}),
                    ),
                    (
                        v["underlyingApy"].as_f64().context("underlying")? * 100.,
                        V::Null,
                    ),
                ])
            }
            _ => {
                let v = self.h.get(
                    "https://fapi.binance.com/fapi/v1/premiumIndex",
                    &[("symbol", s(&r["symbol"]))],
                )?;
                let rate = number(&v["lastFundingRate"])?;
                Ok(vec![(annual(rate), json!({"rate_8h":rate}))])
            }
        }
    }
    pub(super) fn refs(&self) -> Result<String> {
        let prev = document(self.db, "rate_refs")?;
        let mut rows = vec![];
        let mut fresh = false;
        for kind in ["aave", "pendle", "funding"] {
            for r in list(&self.c["refs"][kind]) {
                let ids = match kind {
                    "aave" => ["supply", "borrow"]
                        .map(|suffix| {
                            format!("aave-{}-{}-{suffix}", s(&r["chain"]), s(&r["symbol"]))
                                .to_lowercase()
                        })
                        .to_vec(),
                    "pendle" => vec![s(&r["implied_id"]).into(), s(&r["underlying_id"]).into()],
                    _ => vec![s(&r["id"]).into()],
                };
                let rates = self.rates(kind, r).unwrap_or_default();
                for (i, id) in ids.iter().enumerate() {
                    if let Some((v, extra)) = rates.get(i) {
                        let series = self.cat.series.get(id).context("ref id")?;
                        let mut label = series.name.clone();
                        if let Some(exp) = extra.get("expiry") {
                            label.push_str(&date(exp)?.format(" %b%d").to_string().to_uppercase())
                        }
                        self.daily(&series.key, &json!(v))?;
                        fresh = true;
                        rows.push(json!({"id":id,"label":label,"value_pct":v,"extra":extra}));
                    } else if let Some(old) =
                        list(&prev["data"]["rows"]).iter().find(|x| x["id"] == *id)
                    {
                        rows.push(old.clone())
                    }
                }
            }
        }
        ensure!(fresh, "all refs sources failed");
        self.save("rate_refs", json!({"rows":rows}), "refs")
    }
    fn funding(&self, r: &V) -> Result<Points> {
        let mut start = 0;
        let mut days = HashMap::new();
        for _ in 0..20 {
            let v = self.h.get(
                "https://fapi.binance.com/fapi/v1/fundingRate",
                &[
                    ("symbol", s(&r["symbol"])),
                    ("limit", "1000"),
                    ("startTime", &start.to_string()),
                ],
            )?;
            let rows = array(&v)?;
            for x in rows {
                if let (Ok(t), Ok(rate)) = (number(&x["fundingTime"]), number(&x["fundingRate"])) {
                    if let Some(d) = DateTime::from_timestamp_millis(t as i64) {
                        let entry = days.entry(d.date_naive()).or_insert((0., 0.));
                        entry.0 += rate;
                        entry.1 += 1.;
                    }
                }
            }
            if rows.len() < 1000 {
                break;
            }
            start = (number(&rows[rows.len() - 1]["fundingTime"])? as i64)
                .checked_add(1)
                .context("funding timestamp")?;
        }
        Ok(days
            .into_iter()
            .map(|(d, (sum, n))| (d, annual(sum / n)))
            .collect())
    }
    fn history_one(&self, kind: &str, r: &V) -> Result<()> {
        let save = |field: &str, p: &Points| {
            self.points(&format!("ref:{}", required(&r[field])?), p, None)
        };
        match kind {
            "llama_chart" => {
                let v = self.h.get(
                    &format!("https://yields.llama.fi/chart/{}", s(&r["pool"])),
                    &[],
                )?;
                save(
                    "series",
                    &array(&v["data"])?
                        .iter()
                        .filter_map(|x| {
                            Some((date(&x["timestamp"]).ok()?, number(&x["apyBase"]).ok()?))
                        })
                        .collect(),
                )
            }
            "pendle" => {
                let v = self.h.get(
                    &format!("{}/apy-history", pendle(r, 2)),
                    &[("time_frame", "day")],
                )?;
                let mut csv = csv::Reader::from_reader(required(&v["results"])?.as_bytes());
                let mut a = Points::new();
                let mut b = Points::new();
                for row in csv.deserialize::<HashMap<String, String>>().flatten() {
                    let Some(d) = row
                        .get("timestamp")
                        .and_then(|x| x.parse().ok())
                        .and_then(|t| DateTime::from_timestamp(t, 0))
                    else {
                        continue;
                    };
                    for (key, map) in [("impliedApy", &mut a), ("underlyingApy", &mut b)] {
                        if let Some(val) = row.get(key).and_then(|x| x.parse::<f64>().ok()) {
                            map.insert(d.date_naive(), val * 100.);
                        }
                    }
                }
                save("implied_id", &a)?;
                save("underlying_id", &b)
            }
            _ => save("id", &self.funding(r)?),
        }
    }
    pub(super) fn backfill(&self) -> Result<String> {
        let mut ok = false;
        for kind in ["llama_chart", "pendle", "funding"] {
            for r in list(&self.c["refs"][kind]) {
                ok |= self.history_one(kind, r).is_ok()
            }
        }
        ensure!(ok, "all refs-history sources failed");
        Ok("refs-history".into())
    }
}
