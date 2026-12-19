use gold_reader::{catalog::Catalog, live::Http, writer};
use rusqlite::Connection;
#[test]
#[ignore = "public GETs only, run explicitly with credentials unset"]
fn public_sources() -> anyhow::Result<()> {
    for key in ["FRED_API_KEY", "ZAPI_API_KEY"] {
        assert!(std::env::var_os(key).is_none());
    }
    let c = Catalog::load(include_str!("../../../config.yaml"))?;
    let db = Connection::open_in_memory()?;
    writer::init(&db)?;
    let h = Http::new(None)?;
    let mut ok = true;
    for (name, key, field) in [
        ("macro", "macro_calendar", "releases"),
        ("news", "news", "items"),
        ("fx", "fx_quotes", ""),
    ] {
        let success = h.run(&db, &c, name)?;
        let doc = gold_reader::store::document(&db, key)?;
        let n = if field.is_empty() {
            doc["data"].as_object().map_or(0, |m| m.len())
        } else {
            doc["data"][field].as_array().map_or(0, Vec::len)
        };
        println!("{name}: success={success}, rows={n}");
        ok &= success && (n > 0 || name == "macro");
    }
    assert!(ok);
    Ok(())
}
