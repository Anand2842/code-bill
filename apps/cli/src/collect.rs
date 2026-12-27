//! Collection pipeline: discover -> collect -> attribute -> price -> insert.
//! Idempotent: duplicate events are rejected by the ledger's unique index.

use crate::config::Config;
use devmeter_collectors::{CollectionResult, all_collectors};
use devmeter_core::catalogue::{bundled_catalogue, price_with_catalogue, resolve_price};
use devmeter_core::pricing::{ModelPrice, cached_included_in_input, legacy_rounded_minor};
use devmeter_core::{EXACT_PER_MINOR, PriceOutcome, exact_to_minor};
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

/// Upgrade uninvoiced pre-v2 events from whole-cent to exact costs. Not a
/// repricing: when today's price does not reproduce the stored cents, the
/// price has changed since and the stored amount is kept.
pub fn upgrade_legacy_costs(ledger: &Ledger, cat: &LoadedCatalogue) -> anyhow::Result<()> {
    let rows = ledger.legacy_cost_rows()?;
    if rows.is_empty() {
        return Ok(());
    }
    let costs: Vec<(String, i64)> = rows
        .into_iter()
        .map(|r| {
            let unchanged =
                resolve_price(&cat.prices, &r.provider, &r.model).is_some_and(|(p, _)| {
                    let cached = cached_included_in_input(&r.provider)
                        || cached_included_in_input(&p.provider);
                    legacy_rounded_minor(&r.usage, p, cached) == r.usd_minor
                });
            let exact = price_with_catalogue(&cat.prices, &r.provider, &r.model, &r.usage)
                .usd_exact()
                .filter(|_| unchanged)
                .unwrap_or(r.usd_minor * EXACT_PER_MINOR);
            (r.id, exact)
        })
        .collect();
    ledger.set_exact_costs(&costs)?;
    Ok(())
}

/// Price one event; returns (exact usd cost, confidence, pricing_version_id, family).
pub fn price_event(
    cat: &LoadedCatalogue,
    provider: &str,
    model_id: &str,
    usage: &devmeter_core::TokenUsage,
) -> (Option<i64>, String, Option<String>, Option<String>) {
    let out: PriceOutcome = price_with_catalogue(&cat.prices, provider, model_id, usage);
    let family = resolve_price(&cat.prices, provider, model_id).and_then(|(p, _)| p.family.clone());
    let pv = out
        .pricing_version()
        .map(|v| format!("{}:{}", slug_model(provider, model_id), v));
    (out.usd_exact(), out.confidence().to_string(), pv, family)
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
                ev2.accounting.api_equivalent_minor = usd.map(exact_to_minor);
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
        assert_eq!(usd, Some((300 + 150 + 15) * EXACT_PER_MINOR));
        let (usd2, conf2, _, _) = price_event(&cat, "acme", "no-such-model", &usage);
        assert_eq!(conf2, "unpriced");
        assert_eq!(usd2, None);
    }

    /// 1,000 small messages: 1.0.x priced each at $0.00 instead of $4.82 total.
    #[test]
    fn small_events_keep_their_cost() {
        let cat = load_catalogue(&Config::default());
        let usage = devmeter_core::TokenUsage {
            input_tokens: Some(5),
            output_tokens: Some(150),
            cache_read_tokens: Some(6000),
            cache_write_tokens: Some(200),
            reasoning_tokens: None,
            total_tokens: None,
        };
        let (one, ..) = price_event(&cat, "anthropic", "claude-sonnet-4-5", &usage);
        assert_eq!(exact_to_minor(one.unwrap() * 1000), 482);
    }

    #[test]
    fn upgrades_old_ledger_without_repricing() {
        let dir = std::env::temp_dir().join(format!("devmeter-test-{}", devmeter_db::new_id()));
        let path = dir.join("old.db");
        {
            // Recreate a v1 ledger: no exact column, no charges table.
            let db = Ledger::open(&path).unwrap();
            db.ensure_model("anthropic", "claude-sonnet-4-5", None)
                .unwrap();
            db.ensure_agent("claude-code").unwrap();
            db.conn
                .execute_batch(
                    "DROP TABLE invoice_subscription_charges;
                     ALTER TABLE usage_events DROP COLUMN api_equivalent_usd_exact;
                     PRAGMA user_version=1;",
                )
                .unwrap();
            let model: String = db
                .conn
                .query_row("SELECT id FROM models", [], |r| r.get(0))
                .unwrap();
            // small: stored 0c, really 0.482c. repriced: stored 9c, not today's
            // price. invoiced: frozen.
            for (id, cents, invoice) in [
                ("small", 0, "NULL"),
                ("repriced", 9, "NULL"),
                ("invoiced", 0, "'inv'"),
            ] {
                db.conn
                    .execute_batch(&format!(
                        "INSERT INTO usage_events(id,source_event_id,agent_id,model_id,input_tokens,output_tokens,cache_read_tokens,cache_write_tokens,api_equivalent_usd_minor,confidence,invoiced_invoice_id,occurred_at,created_at) \
                         VALUES('{id}','{id}','claude-code','{model}',5,150,6000,200,{cents},'priced',{invoice},'2026-11-01T00:00:00Z','x')"
                    ))
                    .unwrap();
            }
        }
        let cat = load_catalogue(&Config::default());
        for _ in 0..2 {
            let db = Ledger::open(&path).unwrap();
            upgrade_legacy_costs(&db, &cat).unwrap();
            let exact = |id: &str| -> Option<i64> {
                db.conn
                    .query_row(
                        "SELECT api_equivalent_usd_exact FROM usage_events WHERE id=?1",
                        [id],
                        |r| r.get(0),
                    )
                    .unwrap()
            };
            assert_eq!(exact("small"), Some(481_500));
            assert_eq!(exact("repriced"), Some(9 * EXACT_PER_MINOR));
            assert_eq!(exact("invoiced"), None);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
