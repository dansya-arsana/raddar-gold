use gold_reader::{catalog, store};
mod panels;

use anyhow::Result;
use axum::{
    extract::{Path, Query, State},
    http::{Method, StatusCode},
    routing::get,
    Json, Router,
};
use catalog::Catalog;
use chrono::{DateTime, Days, Utc};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Arc};
use store::*;
use tower_http::cors::{Any, CorsLayer};

struct Reader {
    db: String,
    catalog: Catalog,
}
enum Request {
    Health,
    Dashboard,
    Recessions,
    Series(String, String),
}
type Body = (StatusCode, Json<Value>);

fn read(db: &Connection, cat: &Catalog, req: Request, now: DateTime<Utc>) -> Result<Body> {
    let body = match req {
        Request::Dashboard => panels::dashboard(db, cat, now)?,
        Request::Health => {
            let rows = statuses(db)?;
            let ok = rows.iter().all(|s| match s["last_error_at"].as_str() {
                None | Some("") => true,
                Some(t) => s["last_success"].as_str().is_some_and(|x| x >= t),
            });
            let mut health = json!({"ok":ok,"fetchers":rows});
            if rows.iter().any(|r| r["name"] == "cycle") {
                let mut bad = vec![];
                for id in [
                    "DXY",
                    "vix",
                    "t10y2y",
                    "real-10y",
                    "breakeven-10y",
                    "gold-silver",
                ] {
                    let key = if id == "DXY" { "fx" } else { "cycle" };
                    let p = points(db, &format!("{key}:{id}"))?;
                    if p.keys()
                        .next_back()
                        .is_none_or(|d| !(0..=4).contains(&(now.date_naive() - *d).num_days()))
                    {
                        bad.push(id);
                    }
                }
                let doc = document(db, "fx_quotes")?;
                let stamp = doc["data"]["DXY"]["ts"]
                    .as_str()
                    .and_then(|x| x.parse::<DateTime<Utc>>().ok());
                if stamp
                    .is_none_or(|t| t > now || (now.date_naive() - t.date_naive()).num_days() > 4)
                {
                    bad.push("DXY.quote")
                }
                health["stale_required"] = json!(bad);
                health["ok"] = json!(ok && bad.is_empty());
                health["status"] = if ok && bad.is_empty() {
                    panels::cycle(db, cat, now.date_naive())?["status"].clone()
                } else {
                    json!("unhealthy")
                };
            }
            health
        }
        Request::Recessions => bands(points(db, "cycle:usrec")?),
        Request::Series(id, range) => {
            let days = match range.as_str() {
                "1y" => 365,
                "5y" => 1825,
                "10y" => 3650,
                "max" => 0,
                _ => {
                    return Ok((
                        StatusCode::UNPROCESSABLE_ENTITY,
                        Json(
                            json!({"detail":[{"type":"literal_error","loc":["query","range"],
                        "msg":"Input should be '1y', '5y', '10y' or 'max'","input":range,
                        "ctx":{"expected":"'1y', '5y', '10y' or 'max'"}}]}),
                        ),
                    ))
                }
            };
            let Some(s) = cat.series.get(&id) else {
                return Ok((
                    StatusCode::NOT_FOUND,
                    Json(json!({"detail":format!("unknown series: {id}")})),
                ));
            };
            let mut p = transform(points(db, &s.key)?, &s.transform)?;
            if days != 0 {
                p = p.split_off(&(now.date_naive() - Days::new(days)));
            }
            json!({"id":id,"name":s.name,"unit":s.unit,"points":p.into_iter().collect::<Vec<_>>()})
        }
    };
    Ok((StatusCode::OK, Json(body)))
}

fn open(path: &str) -> Result<Connection> {
    Ok(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}
async fn serve(state: Arc<Reader>, req: Request) -> Body {
    let result = tokio::task::spawn_blocking(move || -> Result<Body> {
        let mut db = open(&state.db)?;
        let tx = db.transaction()?;
        read(&tx, &state.catalog, req, Utc::now())
    })
    .await;
    match result {
        Ok(Ok(body)) => body,
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"detail":"collector unavailable"})),
        ),
    }
}

async fn series(
    State(state): State<Arc<Reader>>,
    Path(id): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Body {
    serve(
        state,
        Request::Series(
            id,
            params.get("range").cloned().unwrap_or_else(|| "10y".into()),
        ),
    )
    .await
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let config = args
        .next()
        .ok_or_else(|| anyhow::anyhow!("usage: gold-reader CONFIG.yaml DB_PATH [PORT]"))?;
    let db = args
        .next()
        .ok_or_else(|| anyhow::anyhow!("DB_PATH required"))?;
    let port = args
        .next()
        .unwrap_or_else(|| "8787".into())
        .parse::<u16>()?;
    let catalog = Catalog::load(&std::fs::read_to_string(config)?)?;
    gold_reader::writer::validate(&open(&db)?)?;
    let app = Router::new()
        .route("/api/series/{id}", get(series))
        .route(
            "/api/dashboard",
            get(|State(s)| serve(s, Request::Dashboard)),
        )
        .route(
            "/api/recessions",
            get(|State(s)| serve(s, Request::Recessions)),
        )
        .route("/healthz", get(|State(s)| serve(s, Request::Health)))
        .layer(
            CorsLayer::new()
                .allow_methods([Method::GET])
                .allow_origin(Any),
        )
        .with_state(Arc::new(Reader { db, catalog }));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("{}", listener.local_addr()?);
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cat() -> Catalog {
        Catalog::load(include_str!("../../../config.yaml")).unwrap()
    }
    #[test]
    fn catalog_and_dashboard() -> Result<()> {
        let c = cat();
        assert_eq!(c.series["aave-base-usdc-supply"].name, "AAVE USDC BASE SUP");
        assert_eq!(c.series["USCB"].key, "cb:US");
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE series_points(series_id TEXT,d TEXT,value REAL);
 CREATE TABLE docs(key TEXT,payload TEXT,updated_at TEXT,source TEXT);
 CREATE TABLE fetcher_status(name TEXT,last_success TEXT,last_error TEXT,last_error_at TEXT,active_source TEXT);
 INSERT INTO series_points VALUES ('idx:SPX','2025-12-31',100),('idx:SPX','2026-01-05',105),('macro:us-cpi-yoy','2025-01-01',100),('macro:us-cpi-yoy','2026-01-01',103);
 INSERT INTO docs VALUES ('equity_quotes','{\"SPX\":{\"ts\":\"2026-01-05T12:00:00Z\",\"source\":\"sample\",\"delayed\":false,\"last\":105},\"DJI\":{}}','2026-01-05T12:00:00Z','sample');
 INSERT INTO fetcher_status VALUES ('cycle',NULL,'failure','2026-01-01',NULL);")?;
        let now = "2026-01-05T12:00:00Z".parse()?;
        let out = read(&db, &c, Request::Dashboard, now)?.1 .0;
        let p = &out["panels"];
        assert_eq!(p.as_object().unwrap().len(), 11);
        assert_eq!(p["cycle"]["tabs"].as_array().unwrap().len(), 6);
        assert_eq!(p["equity"]["rows"][0]["chg_1d"], 5.0);
        assert_eq!(p["equity"]["rows"][0]["chg_ytd"], 5.0);
        assert_eq!(p["equity"]["rows"].as_array().unwrap().len(), 1);
        assert_eq!(read(&db, &c, Request::Health, now)?.1 .0["ok"], false);
        let req = |id: &str, r: &str| Request::Series(id.into(), r.into());
        assert_eq!(
            read(&db, &c, req("us-cpi-yoy", "1y"), now)?.1 .0["points"],
            json!([["2026-01-01", 3.0]])
        );
        assert_eq!(read(&db, &c, req("missing", "max"), now)?.0, 404);
        assert_eq!(read(&db, &c, req("SPX", "bad"), now)?.0, 422);
        Ok(())
    }
    #[test]
    fn math() -> Result<()> {
        let p: Points = [
            ("2023-02-28", 0.),
            ("2024-02-29", 1.),
            ("2024-03-01", 0.),
            ("2024-03-03", 1.),
        ]
        .into_iter()
        .map(|(d, v)| (d.parse().unwrap(), v))
        .collect();
        assert_eq!(
            bands(p.clone()),
            json!({"bands":[["2024-02-29","2024-03-01"],["2024-03-03","2024-03-03"]]})
        );
        assert!(transform(p.clone(), "yoy")?.is_empty());
        assert_eq!(transform(p.clone(), "pct_prev")?.len(), 1);
        assert_eq!(transform(p, "diff")?.len(), 3);
        assert_eq!(round2(2.675), 2.67);
        Ok(())
    }
}
