//! Collection pipeline: discover -> collect -> attribute -> price -> insert.
//! Idempotent: duplicate events are rejected by the ledger's unique index.

use crate::config::Config;
use devmeter_collectors::{CollectionResult, all_collectors};
use devmeter_core::PriceOutcome;
use devmeter_core::catalogue::{bundled_catalogue, price_with_catalogue};
use devmeter_core::pricing::ModelPrice;
use devmeter_db::Ledger;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Default, Clone)]
pub struct CollectReport {
    pub inserted: usize,
    pub updated: usize,
    pub duplicates: usize,
    pub skipped_malformed: usize,
    pub sources_scanned: usize,
    pub per_agent: HashMap<String, usize>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct LoadedCatalogue {
    pub prices: Vec<ModelPrice>,
    pub version: String,
    pub source: String,
}

/// Load pricing catalogue: user-updated file (verified at update time)
/// takes precedence, else the bundled catalogue. Local overrides from
/// config are applied last.
pub fn load_catalogue(cfg: &Config) -> LoadedCatalogue {
    let user_path: PathBuf = crate::config::global_dir()
        .join("pricing")
        .join("catalogue.json");
    let mut prices: Vec<ModelPrice> = bundled_catalogue();
    let mut version = devmeter_core::catalogue::CATALOGUE_VERSION.to_string();
    let mut source = "bundled".to_string();
    if let Ok(text) = std::fs::read_to_string(&user_path) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(models) = v.get("models").and_then(|m| m.as_array()) {
                let mut loaded: Vec<ModelPrice> = Vec::new();
                for m in models {
                    let get = |k: &str| m.get(k).and_then(|x| x.as_i64());
                    loaded.push(ModelPrice {
                        provider: m
                            .get("provider")
                            .and_then(|x| x.as_str())
                            .unwrap_or("unknown")
                            .into(),
                        model_id: m
                            .get("model_id")
                            .and_then(|x| x.as_str())
                            .unwrap_or("unknown")
                            .into(),
                        family: m.get("family").and_then(|x| x.as_str()).map(str::to_string),
                        input_per_million: get("input_per_million").unwrap_or(0),
                        output_per_million: get("output_per_million").unwrap_or(0),
                        cache_read_per_million: get("cache_read_per_million"),
                        cache_write_per_million: get("cache_write_per_million"),
                        cached_input_per_million: get("cached_input_per_million"),
                        currency: "USD".into(),
                        verified: m.get("verified").and_then(|x| x.as_bool()).unwrap_or(false),
                    });
                }
                if !loaded.is_empty() {
                    prices = loaded;
                    version = v
                        .get("catalogue_version")
                        .and_then(|x| x.as_str())
                        .unwrap_or(&version)
                        .to_string();
                    source = user_path.display().to_string();
                }
            }
        }
    }
    // Local contractual overrides win over any published price.
    for (model_id, ov) in &cfg.model_overrides {
        if let Some(p) = prices.iter_mut().find(|p| &p.model_id == model_id) {
            if let Some(v) = ov.input_per_million {
                p.input_per_million = v;
            }
            if let Some(v) = ov.output_per_million {
                p.output_per_million = v;
            }
            if ov.cache_read_per_million.is_some() {
                p.cache_read_per_million = ov.cache_read_per_million;
            }
            if ov.cache_write_per_million.is_some() {
                p.cache_write_per_million = ov.cache_write_per_million;
            }
            if ov.cached_input_per_million.is_some() {
                p.cached_input_per_million = ov.cached_input_per_million;
            }
        }
    }
    LoadedCatalogue {
        prices,
        version,
        source,
    }
}

/// Price one event; returns (usd_minor, confidence, pricing_version_id, family).
pub fn price_event(
    cat: &LoadedCatalogue,
    provider: &str,
    model_id: &str,
    usage: &devmeter_core::TokenUsage,
) -> (Option<i64>, String, Option<String>, Option<String>) {
    let out: PriceOutcome = price_with_catalogue(&cat.prices, provider, model_id, usage);
    let family = devmeter_core::catalogue::resolve_price(&cat.prices, provider, model_id)
        .and_then(|(p, _)| p.family.clone());
    let pv = out
        .pricing_version()
        .map(|v| format!("{}:{}", slug_model(provider, model_id), v));
    (out.usd_minor(), out.confidence().to_string(), pv, family)
}

fn slug_model(provider: &str, model_id: &str) -> String {
    format!(
        "{}:{}",
        devmeter_db::slug(provider),
        devmeter_db::slug(model_id)
    )
}

/// Run incremental collection for all collectors.
pub fn collect_all(
    ledger: &Ledger,
    cfg: &Config,
    cat: &LoadedCatalogue,
    only_agent: Option<&str>,
) -> CollectReport {
    let mut report = CollectReport::default();
    for collector in all_collectors() {
        if let Some(only) = only_agent {
            if collector.id() != only {
                continue;
            }
        }
        let agent = collector.id().to_string();
        let sources = match collector.discover_sources() {
            Ok(s) => s,
            Err(e) => {
                report
                    .warnings
                    .push(format!("{agent}: discover failed: {e}"));
                continue;
            }
        };
        for source in &sources {
            report.sources_scanned += 1;
            let cursor = ledger.get_cursor(&source.key).unwrap_or(None);
            // Snapshot registered projects: Ledger (rusqlite Connection) is
            // !Sync, so the attribution closure works on this owned snapshot
            // with the same longest-prefix rule as Ledger::project_for_cwd.
            let snapshot: Vec<(String, String, Option<String>)> = ledger
                .list_projects()
                .unwrap_or_default()
                .into_iter()
                .map(|p| (p.root_path, p.id, p.client_id))
                .collect();
            let attribute = move |cwd: &str| -> Option<(String, Option<String>)> {
                let norm = devmeter_db::normalize_path(cwd);
                let mut best: Option<&(String, String, Option<String>)> = None;
                for cand in &snapshot {
                    let root = devmeter_db::normalize_path(&cand.0);
                    if norm == root || norm.starts_with(&format!("{}/", root.trim_end_matches('/')))
                    {
                        let better = match best {
                            None => true,
                            Some(b) => root.len() > devmeter_db::normalize_path(&b.0).len(),
                        };
                        if better {
                            best = Some(cand);
                        }
                    }
                }
                best.map(|b| (b.1.clone(), b.2.clone()))
            };
            let result: CollectionResult =
                match collector.collect(source, cursor.as_ref(), &attribute) {
                    Ok(r) => r,
                    Err(e) => {
                        report
                            .warnings
                            .push(format!("{agent}: {}: {e}", source.path.display()));
                        continue;
                    }
                };
            report.skipped_malformed += result.skipped_malformed;
            if !result.note.is_empty() {
                report.warnings.push(format!(
                    "{agent}: {}: {}",
                    source.path.display(),
                    result.note
                ));
            }
            for ev in &result.events {
                let (usd, confidence, pv, family) =
                    price_event(cat, &ev.model.provider, &ev.model.model_id, &ev.usage);
                let mut ev2 = ev.clone();
                ev2.accounting.api_equivalent_minor = usd;
                ev2.accounting.confidence = confidence;
                ev2.accounting.pricing_version = pv.clone();
                match ledger.insert_event(&ev2, usd, pv.as_deref(), family.as_deref()) {
                    Ok(devmeter_db::InsertOutcome::Inserted) => {
                        report.inserted += 1;
                        *report.per_agent.entry(agent.clone()).or_insert(0) += 1;
                    }
                    Ok(devmeter_db::InsertOutcome::Updated) => {
                        report.updated += 1;
                    }
                    Ok(devmeter_db::InsertOutcome::Duplicate) => report.duplicates += 1,
                    Err(e) => report.warnings.push(format!("insert {agent}: {e}")),
                }
            }
            if let Err(e) = ledger.set_cursor(&source.key, &result.cursor) {
                report.warnings.push(format!("cursor {agent}: {e}"));
            }
        }
        let _ = cfg; // cfg reserved for future interval tuning
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn price_event_known_and_unknown() {
        let cfg = Config::default();
        let cat = load_catalogue(&cfg);
        let usage = devmeter_core::TokenUsage {
            input_tokens: Some(1_000_000),
            output_tokens: Some(100_000),
            cache_read_tokens: Some(500_000),
            cache_write_tokens: None,
            reasoning_tokens: None,
            total_tokens: None,
        };
        let (usd, conf, _, _) = price_event(&cat, "anthropic", "claude-sonnet-4-5", &usage);
        assert_eq!(conf, "priced");
        assert_eq!(usd, Some(300 + 150 + 15));
        let (usd2, conf2, _, _) = price_event(&cat, "acme", "no-such-model", &usage);
        assert_eq!(conf2, "unpriced");
        assert_eq!(usd2, None);
    }
}
