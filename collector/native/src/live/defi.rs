use super::*;
fn pool(x: &V, c: &V, t: &V) -> Result<V> {
    let opt = |k: &str| {
        if x[k].is_null() {
            Ok(None)
        } else {
            number(&x[k]).map(Some)
        }
    };
    Ok(json!({
        "tier": t["label"],
        "chain": c["name"],
        "chain_id": c["id"],
        "pool_address": required(&x["pool_address"])?,
        "protocol": required(&x["protocol_name"])?,
        "pool": required(&x["pool_name"])?,
        "apy": number(&x["combined_apy"])?,
        "apy_7d": opt("averageCombinedApy7Days")?,
        "apy_30d": opt("averageCombinedApy30Days")?,
        "tvl_usd": opt("tvlUsd")?,
        "url": x["url"]
    }))
}
fn market(x: &V, chains: &[V]) -> Result<V> {
    let id = number(&x["chain"]["id"])? as i64;
    let c = chains.iter().find(|c| c["id"] == id).context("chain")?;
    let state = &x["state"];
    let rate = |k: &str| -> Result<f64> {
        let v = number(&state[k])? * 100.;
        ensure!(v > -100. && v < 200., "APY");
        Ok(v)
    };
    Ok(json!({
        "chain": c["name"],
        "chain_id": id,
        "market_id": required(&x["marketId"])?,
        "collateral": required(&x["collateralAsset"]["symbol"])?,
        "lltv_pct": number(&x["lltv"])?/1e18*100.,
        "supply_apy": rate("supplyApy")?,
        "borrow_apy": rate("borrowApy")?,
        "utilization_pct": number(&state["utilization"])?*100.,
        "tvl_usd": number(&state["supplyAssetsUsd"])?
    }))
}
fn side(levels: &V, ask: bool, days: f64) -> Result<(Option<f64>, f64)> {
    let mut best = if ask { f64::INFINITY } else { 0. };
    let mut depth = 0.;
    for x in list(levels).iter().filter(|x| x.is_object()) {
        let p = number(&x["price"])? / 1e18;
        best = if ask { best.min(p) } else { best.max(p) };
        depth += number(&x["assets"])?;
    }
    let apy = (best > 0. && best <= 1.5)
        .then(|| ((1. / best).powf(365. / days) - 1.) * 100.)
        .filter(|x| x.is_finite());
    Ok((apy, depth / 1e6))
}
fn book(x: &V, c: &V, symbols: &V, now: DateTime<Utc>) -> Result<V> {
    ensure!(
        required(&x["loan_token"])?.eq_ignore_ascii_case(required(&c["usdc"])?),
        "asset"
    );
    let ts = number(&x["maturity"])? as i64;
    let d = DateTime::from_timestamp(ts, 0)
        .context("maturity")?
        .date_naive();
    let days = (ts as f64 - now.timestamp_micros() as f64 / 1e6) / 86400.;
    ensure!(days > 0., "expired");
    let (lend, ask) = side(&x["asks"], true, days)?;
    let (borrow, bid) = side(&x["bids"], false, days)?;
    let mut names = vec![];
    for token in list(&x["collaterals"]) {
        let addr = required(&token["token"])?;
        names.push(
            symbols
                .as_object()
                .into_iter()
                .flatten()
                .find(|(k, _)| k.eq_ignore_ascii_case(addr))
                .map(|(_, v)| s(v).to_owned())
                .unwrap_or_else(|| format!("{}…", addr.chars().take(6).collect::<String>())),
        )
    }
    if names.is_empty() {
        names.push("—".into())
    }
    Ok(json!({
        "chain": c["name"],
        "market_id": required(&x["market_id"])?,
        "maturity": d,
        "days": days,
        "lend_apy": lend,
        "borrow_apy": borrow,
        "ask_depth_usd": ask,
        "bid_depth_usd": bid,
        "collateral": names.join("+")
    }))
}
impl Run<'_> {
    pub(super) fn daily(&self, id: &str, v: &V) -> Result<()> {
        self.points(
            id,
            &Points::from([(self.now.date_naive(), number(v)?)]),
            None,
        )
    }
    fn guarded(&self, key: &str, rows: Vec<V>, source: &str) -> Result<String> {
        if rows.is_empty() && !list(&document(self.db, key)?["data"]["rows"]).is_empty() {
            return Ok(source.into());
        }
        self.save(key, json!({"rows":rows}), source)
    }
    pub(super) fn pools(&self) -> Result<String> {
        let d = &self.c["defi"];
        let mut seen = HashSet::new();
        let mut rows = vec![];
        let mut ok = false;
        for t in list(&d["strategies"]) {
            let url = format!(
                "{}/{}",
                required(&self.c["zyfai_base"])?,
                required(&t["id"])?
            );
            let mut tier = vec![];
            for c in list(&d["chains"]) {
                let id = c["id"].to_string();
                let Ok(body) = self.h.get(
                    &url,
                    &[
                        ("asset", s(&d["asset"])),
                        ("chainId", &id),
                        ("status", "live"),
                    ],
                ) else {
                    continue;
                };
                let Ok(data) = array(&body["data"]) else {
                    continue;
                };
                ok = true;
                for r in data.iter().filter_map(|x| pool(x, c, t).ok()) {
                    let key = format!("defi:{id}:{}", s(&r["pool_address"]).to_lowercase());
                    if seen.insert(key.clone()) {
                        self.daily(&key, &r["apy"])?;
                        tier.push(r)
                    }
                }
            }
            tier.sort_by(|a, b| {
                b["apy"]
                    .as_f64()
                    .partial_cmp(&a["apy"].as_f64())
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            rows.extend(tier);
        }
        ensure!(ok, "all zyfai endpoints failed");
        self.guarded("defi_pools", rows, "zyfai")
    }
    pub(super) fn morpho(&self) -> Result<String> {
        let d = &self.c["defi"];
        let chains = array(&d["chains"])?;
        let ids = json!(chains.iter().map(|c| &c["id"]).collect::<Vec<_>>());
        let assets = json!(chains
            .iter()
            .map(|c| s(&c["usdc"]).to_lowercase())
            .collect::<Vec<_>>());
        let first = d["morpho_first"].as_u64().unwrap_or(25);
        let query=format!("{{ markets(first: {first}, where: {{ chainId_in: {ids}, loanAssetAddress_in: {assets}, listed: true }}, orderBy: SupplyAssetsUsd, orderDirection: Desc) {{ items {{ marketId lltv chain {{ id }} loanAsset {{ symbol }} collateralAsset {{ symbol }} state {{ supplyApy borrowApy utilization supplyAssetsUsd }} }} }} }}");
        let body = self
            .h
            .post(required(&d["morpho_graphql"])?, json!({"query":query}))?;
        ensure!(body.get("errors").is_none(), "GraphQL errors");
        let mut rows: Vec<_> = array(&body["data"]["markets"]["items"])?
            .iter()
            .filter_map(|x| market(x, chains).ok())
            .collect();
        rows.sort_by(|a, b| {
            b["tvl_usd"]
                .as_f64()
                .partial_cmp(&a["tvl_usd"].as_f64())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for r in &rows {
            for side in ["supply", "borrow"] {
                self.daily(
                    &format!("mkt-{side}:{}:{}", r["chain_id"], s(&r["market_id"])),
                    &r[format!("{side}_apy")],
                )?
            }
        }
        self.guarded("morpho_markets", rows, "morpho-blue")
    }
    fn books(&self, c: &V) -> Result<Vec<V>> {
        let mut rows = vec![];
        let mut cursor = String::new();
        let id = c["id"].to_string();
        for _ in 0..10 {
            let mut p = vec![("chain_ids", id.as_str()), ("limit", "20")];
            if !cursor.is_empty() {
                p.push(("cursor", &cursor))
            }
            let body = self.h.get(
                &format!("{}/books", required(&self.c["midnight_base"])?),
                &p,
            )?;
            rows.extend(
                array(&body["data"])?
                    .iter()
                    .filter_map(|x| book(x, c, &self.c["defi"]["token_symbols"], self.now).ok()),
            );
            cursor = s(&body["cursor"]).into();
            if cursor.is_empty() {
                break;
            }
        }
        Ok(rows)
    }
    pub(super) fn midnight(&self) -> Result<String> {
        let d = &self.c["defi"];
        let mut rows = vec![];
        let mut ok = false;
        let mut attempted = false;
        for c in list(&d["chains"]) {
            if list(&d["midnight_chains"]).contains(&c["id"]) {
                attempted = true;
                if let Ok(page) = self.books(c) {
                    ok = true;
                    rows.extend(page)
                }
            }
        }
        ensure!(!attempted || ok, "all midnight chains failed");
        rows.sort_by(|a, b| s(&a["maturity"]).cmp(s(&b["maturity"])));
        self.save("midnight_curve", json!({"rows":rows}), "morpho")
    }
}
