//! Explicit collector worker. Reader never constructs a Client.
mod calendar;
mod defi;
mod markets;
mod refs;
use crate::{
    catalog::{list, Catalog},
    ingest,
    store::{document, Points},
    writer::*,
};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Datelike, Duration, NaiveDate as Date, SecondsFormat, Utc};
use reqwest::blocking::Client;
use rusqlite::Connection;
use serde_json::{json, Value as V};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    env,
    io::Read,
    sync::Mutex,
    time::Instant,
};
type Cache = HashMap<(String, String), (Instant, V)>;
pub struct Http {
    client: Client,
    mock: Option<u16>,
    fred: String,
    zapi: String,
    symbols: HashSet<String>,
    ttl: f64,
    cache: Mutex<Cache>,
    calendar: Mutex<()>,
}
type Params<'a> = &'a [(&'a str, &'a str)];
fn s(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
fn required(v: &V) -> Result<&str> {
    v.as_str()
        .filter(|x| !x.is_empty())
        .context("missing string")
}
fn array(v: &V) -> Result<&Vec<V>> {
    v.as_array().context("missing array")
}
fn iso(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(
        if t.timestamp_subsec_micros() == 0 {
            SecondsFormat::Secs
        } else {
            SecondsFormat::Micros
        },
        true,
    )
}
fn date(v: &V) -> Result<Date> {
    Ok(s(v).get(..10).context("short date")?.parse()?)
}
impl Http {
    pub fn new(mock: Option<u16>) -> Result<Self> {
        let mut b = Client::builder()
            .user_agent("raddar-gold/0.1 (+https://github.com/dansya-arsana/raddar-gold)")
            .timeout(std::time::Duration::from_secs(30));
        b = b.redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 10
                || attempt.url().scheme() != "https"
                || attempt
                    .previous()
                    .iter()
                    .any(|u| matches!(u.host_str(), Some("api.zapi.ink" | "api.stlouisfed.org")))
            {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }));
        if mock.is_some() {
            b = b.no_proxy().redirect(reqwest::redirect::Policy::none())
        }
        let key = |name| {
            if mock.is_some() {
                "fixture".into()
            } else {
                env::var(name).unwrap_or_default().trim().to_string()
            }
        };
        let ttl = env::var("ZAPI_YAHOO_TTL")
            .unwrap_or("900".into())
            .parse::<f64>()?;
        ensure!(ttl.is_finite() && ttl > 0., "invalid fallback TTL");
        Ok(Self {
            client: b.build()?,
            mock,
            fred: key("FRED_API_KEY"),
            zapi: key("ZAPI_API_KEY"),
            symbols: env::var("ZAPI_YAHOO_SYMBOLS")
                .unwrap_or("DX-Y.NYB,GC=F,SI=F".into())
                .split(',')
                .map(|x| x.trim().to_owned())
                .filter(|x| !x.is_empty())
                .collect(),
            ttl,
            cache: Mutex::default(),
            calendar: Mutex::default(),
        })
    }
    fn request(&self, url: &str, p: Params, body: Option<V>, paid: bool) -> Result<Vec<u8>> {
        let target = match self.mock {
            Some(port) => format!(
                "http://127.0.0.1:{port}/{}",
                url.trim_start_matches("https://")
            ),
            None => url.to_owned(),
        };
        let mut req = match body {
            Some(v) => self.client.post(target).json(&v),
            None => self.client.get(target),
        }
        .query(p);
        if paid {
            req = req.header("x-api-key", &self.zapi)
        }
        if !url.ends_with(".xls") {
            req = req.timeout(std::time::Duration::from_secs(20))
        }
        let res = req
            .send()
            .map_err(|_| anyhow::anyhow!("HTTP transport error"))?;
        ensure!(res.status().is_success(), "HTTP {}", res.status());
        let mut buf = vec![];
        const MAX: u64 = 32 << 20;
        res.take(MAX + 1)
            .read_to_end(&mut buf)
            .map_err(|_| anyhow::anyhow!("HTTP read failure"))?;
        ensure!(buf.len() <= MAX as usize, "oversize response");
        Ok(buf)
    }
    fn raw(&self, url: &str, p: Params) -> Result<Vec<u8>> {
        self.request(url, p, None, false)
    }
    fn get(&self, url: &str, p: Params) -> Result<V> {
        Ok(serde_json::from_slice(&self.raw(url, p)?)?)
    }
    fn post(&self, url: &str, v: V) -> Result<V> {
        Ok(serde_json::from_slice(&self.request(
            url,
            &[],
            Some(v),
            false,
        )?)?)
    }
    fn fred(&self, id: &str, since: Option<String>) -> Result<Points> {
        ensure!(!self.fred.is_empty(), "missing FRED key");
        let mut p = vec![
            ("series_id", id),
            ("api_key", self.fred.as_str()),
            ("file_type", "json"),
        ];
        if let Some(ref d) = since {
            p.push(("observation_start", d))
        }
        ingest::fred(&self.get("https://api.stlouisfed.org/fred/series/observations", &p)?)
    }
}
struct Run<'a> {
    db: &'a Connection,
    cat: &'a Catalog,
    c: &'a V,
    h: &'a Http,
    now: DateTime<Utc>,
}
impl Run<'_> {
    fn save(&self, key: &str, data: V, source: &str) -> Result<String> {
        put(self.db, key, &data, source, &iso(self.now))?;
        Ok(source.into())
    }
    fn points(&self, key: &str, p: &Points, range: Option<(f64, f64)>) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        upsert(&tx, key, p, range)?;
        tx.commit()?;
        Ok(())
    }
    fn fetch(&self, name: &str) -> Result<String> {
        match name {
            "macro" | "actuals" => {
                let _guard = self.h.calendar.lock().unwrap();
                if name == "macro" {
                    self.calendar()
                } else {
                    self.actuals()
                }
            }
            "news" => self.news(),
            "bonds" => self.bonds(),
            "macro_history" | "cycle" => self.history(name == "cycle"),
            "defi" => self.pools(),
            "morpho" => self.morpho(),
            "midnight" => self.midnight(),
            "refs" => self.refs(),
            "refs_history" => self.backfill(),
            "equity" | "fx" | "sectors" => self.quotes(name),
            _ => anyhow::bail!("unknown job"),
        }
    }
}
impl Http {
    pub fn run(&self, db: &Connection, cat: &Catalog, name: &str) -> Result<bool> {
        let r = Run {
            db,
            cat,
            c: &cat.cfg,
            h: self,
            now: Utc::now(),
        };
        let result = r.fetch(name);
        let ts = iso(Utc::now());
        match result {
            Ok(src) => {
                success(db, name, &ts, &src)?;
                Ok(true)
            }
            Err(e) => {
                failure(db, name, &ts, &e.to_string())?;
                eprintln!("{name} failed: {e}");
                Ok(false)
            }
        }
    }
}
