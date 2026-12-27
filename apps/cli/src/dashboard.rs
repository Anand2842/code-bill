//! Local dashboard: Axum server on 127.0.0.1 serving static HTML + JSON API
//! reading the real ledger. No Node, no build step.

use crate::config::Config;
use axum::{Json, Router, extract::State, http::header, routing::get};
use devmeter_db::Ledger;
use std::sync::{Arc, Mutex};

pub struct AppState {
    pub db: Arc<Mutex<Ledger>>,
    pub catalogue_version: String,
    pub cfg: Config,
}

const INDEX_HTML: &str = include_str!("../../../dashboard/index.html");

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/index.html", get(index))
        .route("/api/overview", get(overview))
        .route("/api/costs", get(client_costs))
        .route("/api/projects", get(projects))
        .route("/api/ledger", get(ledger_recent))
        .route("/api/subscriptions", get(subscriptions))
        .route("/api/invoices", get(invoices))
        .with_state(Arc::new(state))
}

async fn index() -> ([(header::HeaderName, &'static str); 1], &'static str) {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        INDEX_HTML,
    )
}

fn lock(state: &Arc<AppState>) -> anyhow::Result<std::sync::MutexGuard<'_, Ledger>> {
    state
        .db
        .lock()
        .map_err(|e| anyhow::anyhow!("db lock poisoned: {e}"))
}

async fn overview(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let db = lock(&state).unwrap();
    let total = db
        .summary(None, None, None, None, false)
        .unwrap_or(devmeter_db::UsageSummary {
            events: 0,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            api_equivalent_usd_minor: 0,
            unpriced_events: 0,
            incomplete_events: 0,
        });
    let unbilled = db.summary(None, None, None, None, true).ok();
    let by_agent: Vec<_> = db.breakdown_by("agent", None).unwrap_or_default()
        .into_iter().map(|(k, e, i, o, c)| serde_json::json!({"agent": k, "events": e, "input_tokens": i, "output_tokens": o, "api_equivalent_usd_minor": c})).collect();
    let by_model: Vec<_> = db.breakdown_by("model", None).unwrap_or_default()
        .into_iter().map(|(k, e, i, o, c)| serde_json::json!({"model": k, "events": e, "input_tokens": i, "output_tokens": o, "api_equivalent_usd_minor": c})).collect();
    let projects = db.list_projects().unwrap_or_default();
    let subs = db.list_subscriptions().unwrap_or_default();
    let sub_total_minor: i64 = subs.iter().map(|s| s.amount_minor).sum();
    Json(serde_json::json!({
        "catalogue_version": state.catalogue_version,
        "events": total.events,
        "input_tokens": total.input_tokens,
        "output_tokens": total.output_tokens,
        "cache_read_tokens": total.cache_read_tokens,
        "cache_write_tokens": total.cache_write_tokens,
        "reasoning_tokens": total.reasoning_tokens,
        "api_equivalent_usd_minor": total.api_equivalent_usd_minor,
        "unpriced_events": total.unpriced_events,
        "incomplete_events": total.incomplete_events,
        "unbilled_events": unbilled.as_ref().map(|u| u.events).unwrap_or(0),
        "unbilled_api_equivalent_usd_minor": unbilled.as_ref().map(|u| u.api_equivalent_usd_minor).unwrap_or(0),
        "unassigned_events": db.unassigned_count().unwrap_or(0),
        "active_projects": projects.iter().filter(|p| p.status == "active").count(),
        "subscription_total_minor": sub_total_minor,
        "by_agent": by_agent,
        "by_model": by_model,
    }))
}

async fn client_costs(
    State(state): State<Arc<AppState>>,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Json<serde_json::Value> {
    let month = q
        .get("month")
        .cloned()
        .unwrap_or_else(|| chrono::Utc::now().format("%Y-%m").to_string());
    let db = lock(&state).unwrap();
    let report = crate::costs::month_window(&month)
        .and_then(|(from, to)| crate::costs::cost_per_client(&db, &state.cfg, &from, &to));
    Json(match report {
        Ok(r) => serde_json::json!({ "month": month, "report": r }),
        Err(e) => serde_json::json!({ "month": month, "error": e.to_string() }),
    })
}

async fn projects(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let db = lock(&state).unwrap();
    let list = db.list_projects().unwrap_or_default();
    let mut out = Vec::new();
    for p in &list {
        let s = db.summary(Some(&p.id), None, None, None, false);
        let (ev, inp, outp, usd) = match s {
            Ok(s) => (
                s.events,
                s.input_tokens,
                s.output_tokens,
                s.api_equivalent_usd_minor,
            ),
            Err(_) => (0, 0, 0, 0),
        };
        out.push(serde_json::json!({
            "id": p.id, "name": p.name, "root_path": p.root_path, "status": p.status,
            "currency": p.currency, "is_internal": p.is_internal,
            "events": ev, "input_tokens": inp, "output_tokens": outp,
            "api_equivalent_usd_minor": usd,
        }));
    }
    Json(serde_json::json!({ "projects": out }))
}

async fn ledger_recent(
    State(state): State<Arc<AppState>>,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Json<serde_json::Value> {
    let limit: i64 = q
        .get("limit")
        .and_then(|v| v.parse().ok())
        .unwrap_or(100)
        .clamp(1, 1000);
    let db = lock(&state).unwrap();
    let events = db.recent_events(limit).unwrap_or_default();
    Json(serde_json::json!({ "events": events }))
}

async fn subscriptions(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let db = lock(&state).unwrap();
    let subs = db.list_subscriptions().unwrap_or_default();
    Json(serde_json::json!({ "subscriptions": subs }))
}

async fn invoices(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let db = lock(&state).unwrap();
    let invs = db.list_invoices().unwrap_or_default();
    Json(serde_json::json!({ "invoices": invs }))
}

pub async fn serve(
    ledger: Ledger,
    cfg: Config,
    catalogue_version: String,
    port: u16,
) -> anyhow::Result<()> {
    let state = AppState {
        db: Arc::new(Mutex::new(ledger)),
        catalogue_version,
        cfg,
    };
    let app = router(state);
    let addr = format!("127.0.0.1:{port}");
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    println!("DevMeter dashboard: http://{addr}  (Ctrl+C to stop)");
    axum::serve(listener, app).await?;
    Ok(())
}
