//! Deterministic single-worker scheduling. Inject elapsed monotonic seconds.
use crate::catalog::list;
use anyhow::{ensure, Context, Result};
use serde_json::Value;
pub struct Job {
    pub name: &'static str,
    pub interval: u64,
    next: u64,
}

impl Job {
    pub fn due(&mut self, elapsed: u64) -> bool {
        if elapsed < self.next {
            return false;
        }
        let late = (elapsed - self.next) % self.interval;
        self.next = elapsed.saturating_add(self.interval - late);
        late <= 30
    }
}

pub fn jobs(cfg: &Value) -> Result<Vec<Job>> {
    let mut out = vec![];
    for name in [
        "equity",
        "bonds",
        "macro",
        "actuals",
        "news",
        "macro_history",
        "defi",
        "midnight",
        "refs",
        "refs_history",
        "morpho",
        "cycle",
        "fx",
        "sectors",
    ] {
        if matches!(name, "fx" | "sectors") && list(&cfg[name]).is_empty() {
            continue;
        }
        let seconds = cfg["cadences"][name].as_u64();
        let interval = match name {
            "macro_history" => 86400,
            "fx" => seconds.unwrap_or(300),
            "sectors" => seconds.unwrap_or(900),
            _ => seconds.context("missing cadence")?,
        };
        ensure!(interval > 0, "zero cadence");
        out.push(Job {
            name,
            interval,
            next: 0,
        });
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cadence() -> Result<()> {
        let mut cfg: Value = serde_yaml_ng::from_str(include_str!("../../../config.yaml"))?;
        let mut plan = jobs(&cfg)?;
        assert_eq!(plan.len(), 14);
        assert!(plan.iter_mut().all(|j| j.due(0)));
        assert!(plan.iter_mut().all(|j| !j.due(1)));
        let eq = plan.iter_mut().find(|j| j.name == "equity").unwrap();
        assert_eq!(eq.interval, 300);
        assert!(!eq.due(331));
        assert!(eq.due(1201));
        assert!(!eq.due(1201));
        cfg["fx"] = Value::Null;
        cfg["sectors"] = Value::Null;
        assert_eq!(jobs(&cfg)?.len(), 12);
        Ok(())
    }
}
