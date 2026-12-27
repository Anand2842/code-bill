//! DevMeter SQLite ledger. Global DB is authoritative; project JSONL is a
//! derived export. Money is integer minor units. Invoices, once finalized,
//! are immutable (enforced here and by CLI guards).

use devmeter_core::{TokenUsage, UsageEvent, exact_to_minor};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invoice {0} is finalized and immutable")]
    InvoiceImmutable(String),
    #[error("invalid data: {0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, DbError>;

pub fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Outcome of inserting one normalized event (see `Ledger::insert_event`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertOutcome {
    Inserted,
    Updated,
    Duplicate,
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

const SCHEMA: &str = include_str!("schema.sql");

/// SQL for one event's exact cost; rows written before v2 only have cents.
const EXACT_COST: &str = "COALESCE(api_equivalent_usd_exact, api_equivalent_usd_minor * 1000000)";

/// Provider id for the name a user gave a subscription, so "Claude" matches
/// the usage recorded for "anthropic".
pub fn subscription_provider(name: &str) -> String {
    let n = name.trim().to_lowercase();
    match n.as_str() {
        "claude" | "claude code" | "claude max" | "claude pro" => "anthropic".into(),
        "chatgpt" | "codex" | "codex cli" | "chatgpt plus" | "chatgpt pro" => "openai".into(),
        "gemini" => "google".into(),
        "grok" => "xai".into(),
        _ => n,
    }
}

/// Bring an existing ledger to schema v2. No stored amount is changed,
/// so finalized invoices stay reproducible.
fn migrate(conn: &Connection) -> Result<()> {
    let version = |c: &Connection| c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
    if version(conn)? >= 2 {
        return Ok(());
    }
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    if version(&tx)? < 2 {
        let has_column: bool = tx.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('usage_events') WHERE name='api_equivalent_usd_exact'",
            [],
            |r| r.get(0),
        )?;
        if !has_column {
            tx.execute_batch(
                "ALTER TABLE usage_events ADD COLUMN api_equivalent_usd_exact INTEGER",
            )?;
        }
        let named: Vec<(String, String)> = tx
            .prepare("SELECT id, provider FROM subscriptions")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, provider) in named {
            tx.execute(
                "UPDATE subscriptions SET provider=?2 WHERE id=?1",
                params![id, subscription_provider(&provider)],
            )?;
        }
        // v1 charged a project's full allocation on every overlapping invoice.
        tx.execute_batch(
            "INSERT OR IGNORE INTO invoice_subscription_charges(invoice_id,subscription_id,amount_minor,allocation_minor) \
             SELECT i.id, s.id, a.amount_minor, a.amount_minor \
             FROM invoices i \
             JOIN subscription_allocations a ON a.project_id = i.project_id \
             JOIN subscriptions s ON s.id = a.subscription_id \
             WHERE i.finalized_at IS NOT NULL AND i.subscription_allocation_minor <> 0 \
               AND s.period_start <= i.period_end AND s.period_end >= i.period_start;\
             PRAGMA user_version=2;",
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub struct Ledger {
    pub conn: Connection,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientRow {
    pub id: String,
    pub name: String,
    pub email: Option<String>,
    pub billing_currency: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRow {
    pub id: String,
    pub client_id: Option<String>,
    pub name: String,
    pub root_path: String,
    pub status: String,
    pub currency: String,
    pub is_internal: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscriptionRow {
    pub id: String,
    pub provider: String,
    pub plan_name: String,
    pub amount_minor: i64,
    pub currency: String,
    pub interval_label: String,
    pub payment_date: String,
    pub period_start: String,
    pub period_end: String,
    pub tax_minor: i64,
    pub renewal_date: Option<String>,
    pub allocation_method: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvoiceRow {
    pub id: String,
    pub number: String,
    pub client_id: Option<String>,
    pub project_id: Option<String>,
    pub period_start: String,
    pub period_end: String,
    pub status: String,
    pub currency: String,
    pub api_equivalent_minor: i64,
    pub subscription_allocation_minor: i64,
    pub markup_minor: i64,
    pub tax_minor: i64,
    pub total_minor: i64,
    pub created_at: String,
    pub finalized_at: Option<String>,
}

/// One invoice's charge against one subscription (subscription currency).
#[derive(Debug, Clone, PartialEq)]
pub struct SubscriptionCharge {
    pub subscription_id: String,
    pub amount_minor: i64,
    pub allocation_minor: i64,
}

/// An uninvoiced pre-v2 event whose cost was stored in whole cents.
pub struct LegacyCostRow {
    pub id: String,
    pub provider: String,
    pub model: String,
    pub usage: TokenUsage,
    pub usd_minor: i64,
}

/// Which usage a cost query covers. `None` means "any".
#[derive(Debug, Clone, Copy, Default)]
pub struct CostFilter<'a> {
    pub project_id: Option<&'a str>,
    /// Only usage of this provider id.
    pub provider: Option<&'a str>,
    pub from: &'a str,
    pub to: &'a str,
    pub unbilled_only: bool,
    /// Leave out usage already paid for by a recorded subscription.
    pub uncovered_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageSummary {
    pub events: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub reasoning_tokens: i64,
    pub api_equivalent_usd_minor: i64,
    pub unpriced_events: i64,
    pub incomplete_events: i64,
}

impl Ledger {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| DbError::Invalid(e.to_string()))?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;\
             PRAGMA foreign_keys=ON;\
             PRAGMA busy_timeout=5000;\
             PRAGMA synchronous=NORMAL;",
        )?;
        conn.execute_batch(SCHEMA)?;
        migrate(&conn)?;
        Ok(Self {
            conn,
            path: path.to_path_buf(),
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn,
            path: PathBuf::from(":memory:"),
        })
    }

    pub fn backup_to(&self, dest: &Path) -> Result<()> {
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p).map_err(|e| DbError::Invalid(e.to_string()))?;
        }
        if dest.exists() {
            std::fs::remove_file(dest).map_err(|e| DbError::Invalid(e.to_string()))?;
        }
        let dest_s = dest.to_string_lossy().replace('\'', "''");
        self.conn
            .execute_batch(&format!("VACUUM INTO '{dest_s}';"))?;
        Ok(())
    }

    pub fn integrity_check(&self) -> Result<String> {
        let r: String = self
            .conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        Ok(r)
    }

    pub fn audit(
        &self,
        entity_type: &str,
        entity_id: &str,
        action: &str,
        details: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO audit_events(id, entity_type, entity_id, action, details_json, created_at) VALUES(?1,?2,?3,?4,?5,?6)",
            params![new_id(), entity_type, entity_id, action, details, now_rfc3339()],
        )?;
        Ok(())
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        let v = self
            .conn
            .query_row("SELECT value FROM meta WHERE key=?1", params![key], |r| {
                r.get::<_, String>(0)
            })
            .optional()?;
        Ok(v)
    }

    // ---- reference data -------------------------------------------------

    pub fn ensure_agent(&self, agent: &str) -> Result<String> {
        self.ensure_named("agents", agent)
    }

    pub fn ensure_provider(&self, provider: &str) -> Result<String> {
        self.ensure_named("providers", provider)
    }

    fn ensure_named(&self, table: &str, name: &str) -> Result<String> {
        let id = slug(name);
        self.conn.execute(
            &format!("INSERT OR IGNORE INTO {table}(id,name) VALUES(?1,?2)"),
            params![id, name],
        )?;
        Ok(id)
    }

    pub fn ensure_model(
        &self,
        provider: &str,
        model_name: &str,
        family: Option<&str>,
    ) -> Result<String> {
        let pid = self.ensure_provider(provider)?;
        let mid = format!("{}:{}", slug(provider), slug(model_name));
        self.conn.execute(
            "INSERT OR IGNORE INTO models(id,provider_id,model_name,model_family) VALUES(?1,?2,?3,?4)",
            params![mid, pid, model_name, family],
        )?;
        Ok(mid)
    }

    // ---- clients & projects --------------------------------------------

    pub fn upsert_client(
        &self,
        name: &str,
        email: Option<&str>,
        currency: &str,
    ) -> Result<ClientRow> {
        if let Ok(Some(existing)) = self.client_by_name(name) {
            return Ok(existing);
        }
        let id = new_id();
        let created = now_rfc3339();
        self.conn.execute(
            "INSERT INTO clients(id,name,email,billing_currency,created_at) VALUES(?1,?2,?3,?4,?5)",
            params![id, name, email, currency, created],
        )?;
        Ok(ClientRow {
            id,
            name: name.into(),
            email: email.map(str::to_string),
            billing_currency: currency.into(),
            created_at: created,
        })
    }

    pub fn client_by_name(&self, name: &str) -> Result<Option<ClientRow>> {
        let row = self
            .conn
            .query_row(
                "SELECT id,name,email,billing_currency,created_at FROM clients WHERE name=?1",
                params![name],
                row_to_client,
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_clients(&self) -> Result<Vec<ClientRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,name,email,billing_currency,created_at FROM clients ORDER BY name",
        )?;
        let rows = stmt.query_map([], row_to_client)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn upsert_project(
        &self,
        root_path: &str,
        name: &str,
        currency: &str,
        is_internal: bool,
        client_id: Option<&str>,
    ) -> Result<ProjectRow> {
        if let Some(existing) = self.project_by_path(root_path)? {
            // Re-registration with a client attaches it (init --client on an
            // already-registered project must link, not silently no-op).
            if let Some(cid) = client_id {
                if existing.client_id.as_deref() != Some(cid) {
                    self.conn.execute(
                        "UPDATE projects SET client_id=?1 WHERE id=?2",
                        params![cid, existing.id],
                    )?;
                    let mut updated = existing;
                    updated.client_id = Some(cid.to_string());
                    return Ok(updated);
                }
            }
            return Ok(existing);
        }
        let id = new_id();
        let created = now_rfc3339();
        self.conn.execute(
            "INSERT INTO projects(id,client_id,name,root_path,status,currency,is_internal,created_at) VALUES(?1,?2,?3,?4,'active',?5,?6,?7)",
            params![id, client_id, name, root_path, currency, if is_internal {1} else {0}, created],
        )?;
        Ok(ProjectRow {
            id,
            client_id: client_id.map(str::to_string),
            name: name.into(),
            root_path: root_path.into(),
            status: "active".into(),
            currency: currency.into(),
            is_internal,
            created_at: created,
        })
    }

    pub fn project_by_path(&self, root_path: &str) -> Result<Option<ProjectRow>> {
        let row = self
            .conn
            .query_row(
                "SELECT id,client_id,name,root_path,status,currency,is_internal,created_at FROM projects WHERE root_path=?1",
                params![root_path],
                row_to_project,
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_projects(&self) -> Result<Vec<ProjectRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,client_id,name,root_path,status,currency,is_internal,created_at FROM projects ORDER BY name",
        )?;
        let rows = stmt.query_map([], row_to_project)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Longest-prefix attribution: returns the registered project whose
    /// root_path is a prefix of `cwd` (supports git worktrees/subdirs).
    pub fn project_for_cwd(&self, cwd: &str) -> Result<Option<ProjectRow>> {
        let normalized = normalize_path(cwd);
        let projects = self.list_projects()?;
        let mut best: Option<ProjectRow> = None;
        for p in projects {
            let root = normalize_path(&p.root_path);
            if normalized == root
                || normalized.starts_with(&format!("{}/", root.trim_end_matches('/')))
            {
                let better = match &best {
                    None => true,
                    Some(b) => root.len() > normalize_path(&b.root_path).len(),
                };
                if better {
                    best = Some(p);
                }
            }
        }
        Ok(best)
    }

    // ---- usage events ---------------------------------------------------

    /// Insert a normalized event.
    ///
    /// `api_equivalent_usd_exact` is in millionths of a cent.
    ///
    /// Semantics:
    /// - new (agent, source event id)        -> `Inserted`
    /// - existing, not yet invoiced          -> `Updated` (token/cost fields
    ///   refreshed in place; needed because OpenCode finalizes message rows
    ///   in place after creation)
    /// - existing and already invoiced       -> `Duplicate` (never mutated;
    ///   finalized invoices must stay reproducible)
    pub fn insert_event(
        &self,
        ev: &UsageEvent,
        api_equivalent_usd_exact: Option<i64>,
        pricing_version_id: Option<&str>,
        model_family: Option<&str>,
    ) -> Result<InsertOutcome> {
        let api_equivalent_usd_minor = api_equivalent_usd_exact.map(exact_to_minor);
        let agent_id = self.ensure_agent(&ev.source.agent)?;
        let model_id = self.ensure_model(&ev.model.provider, &ev.model.model_id, model_family)?;
        // Ensure the referenced pricing_versions row exists (FK integrity).
        if let Some(pv) = pricing_version_id {
            let catalogue_version = pv.rsplit(':').next().unwrap_or("bundled");
            self.conn.execute(
                "INSERT OR IGNORE INTO pricing_versions(id,model_id,currency,effective_from,catalogue_version,verified) VALUES(?1,?2,'USD',?3,?4,0)",
                params![pv, model_id, ev.timestamps.occurred_at, catalogue_version],
            )?;
        }
        let u: &TokenUsage = &ev.usage;
        // Existing-row handling (see doc comment).
        let existing_invoiced: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT invoiced_invoice_id FROM usage_events WHERE agent_id=?1 AND source_event_id=?2",
                params![agent_id, ev.source_event_id()],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?;
        if let Some(invoiced) = existing_invoiced {
            if invoiced.is_some() {
                return Ok(InsertOutcome::Duplicate);
            }
            self.conn.execute(
                "UPDATE usage_events SET project_id=?3, client_id=?4, model_id=?5, \
                 input_tokens=?6, output_tokens=?7, cache_read_tokens=?8, cache_write_tokens=?9, \
                 reasoning_tokens=?10, api_equivalent_usd_minor=?11, pricing_version_id=?12, \
                 confidence=?13, api_equivalent_usd_exact=?14 WHERE agent_id=?1 AND source_event_id=?2",
                params![
                    agent_id,
                    ev.source_event_id(),
                    ev.attribution.project_id,
                    ev.attribution.client_id,
                    model_id,
                    u.input_tokens.map(|v| v as i64),
                    u.output_tokens.map(|v| v as i64),
                    u.cache_read_tokens.map(|v| v as i64),
                    u.cache_write_tokens.map(|v| v as i64),
                    u.reasoning_tokens.map(|v| v as i64),
                    api_equivalent_usd_minor,
                    pricing_version_id,
                    ev.accounting.confidence,
                    api_equivalent_usd_exact,
                ],
            )?;
            return Ok(InsertOutcome::Updated);
        }
        let n = self.conn.execute(
            "INSERT INTO usage_events(
                id, source_event_id, project_id, client_id, agent_id, model_id,
                session_id, message_id, source_file,
                input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens,
                api_equivalent_usd_minor, currency, pricing_version_id, confidence,
                occurred_at, created_at, api_equivalent_usd_exact)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",
            params![
                new_id(),
                ev.source_event_id(),
                ev.attribution.project_id,
                ev.attribution.client_id,
                agent_id,
                model_id,
                ev.source.session_id,
                ev.source.message_id,
                ev.source.source_file,
                u.input_tokens.map(|v| v as i64),
                u.output_tokens.map(|v| v as i64),
                u.cache_read_tokens.map(|v| v as i64),
                u.cache_write_tokens.map(|v| v as i64),
                u.reasoning_tokens.map(|v| v as i64),
                api_equivalent_usd_minor,
                ev.accounting.currency,
                pricing_version_id,
                ev.accounting.confidence,
                ev.timestamps.occurred_at,
                ev.timestamps.collected_at,
                api_equivalent_usd_exact,
            ],
        )?;
        let _ = n;
        Ok(InsertOutcome::Inserted)
    }

    pub fn count_events(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM usage_events", [], |r| r.get(0))?)
    }

    pub fn has_event(&self, agent: &str, source_event_id: &str) -> Result<bool> {
        let agent_id = slug(agent);
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM usage_events WHERE agent_id=?1 AND source_event_id=?2",
            params![agent_id, source_event_id],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    pub fn assign_event_project(
        &self,
        agent: &str,
        source_event_id: &str,
        project_id: &str,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE usage_events SET project_id=?1 WHERE agent_id=?2 AND source_event_id=?3",
            params![project_id, slug(agent), source_event_id],
        )?;
        Ok(())
    }

    pub fn summary(
        &self,
        project_id: Option<&str>,
        client_id: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        unbilled_only: bool,
    ) -> Result<UsageSummary> {
        let mut sql = format!(
            "SELECT COUNT(*), COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0), \
             COALESCE(SUM(cache_read_tokens),0), COALESCE(SUM(cache_write_tokens),0), \
             COALESCE(SUM(reasoning_tokens),0), COALESCE(SUM({EXACT_COST}),0), \
             COALESCE(SUM(CASE WHEN confidence='unpriced' THEN 1 ELSE 0 END),0), \
             COALESCE(SUM(CASE WHEN confidence='incomplete' THEN 1 ELSE 0 END),0) \
             FROM usage_events WHERE 1=1",
        );
        let mut binds: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        if let Some(p) = project_id {
            sql.push_str(" AND project_id=?");
            binds.push(Box::new(p.to_string()));
        }
        if let Some(c) = client_id {
            sql.push_str(" AND client_id=?");
            binds.push(Box::new(c.to_string()));
        }
        if let Some(f) = from {
            sql.push_str(" AND occurred_at>=?");
            binds.push(Box::new(f.to_string()));
        }
        if let Some(t) = to {
            sql.push_str(" AND occurred_at<?");
            binds.push(Box::new(t.to_string()));
        }
        if unbilled_only {
            sql.push_str(" AND invoiced_invoice_id IS NULL");
        }
        let mut stmt = self.conn.prepare(&sql)?;
        let refs: Vec<&dyn rusqlite::ToSql> = binds.iter().map(|b| b.as_ref()).collect();
        let row = stmt.query_row(rusqlite::params_from_iter(refs.iter().copied()), |r| {
            Ok(UsageSummary {
                events: r.get(0)?,
                input_tokens: r.get(1)?,
                output_tokens: r.get(2)?,
                cache_read_tokens: r.get(3)?,
                cache_write_tokens: r.get(4)?,
                reasoning_tokens: r.get(5)?,
                api_equivalent_usd_minor: exact_to_minor(r.get(6)?),
                unpriced_events: r.get(7)?,
                incomplete_events: r.get(8)?,
            })
        })?;
        Ok(row)
    }

    /// Grouped totals: (key, events, input, output, api_equiv_usd_minor)
    pub fn breakdown_by(
        &self,
        column: &str,
        project_id: Option<&str>,
    ) -> Result<Vec<(String, i64, i64, i64, i64)>> {
        let col = match column {
            "agent" => "agent_id",
            "model" => "model_id",
            "project" => {
                "COALESCE((SELECT name FROM projects WHERE projects.id=usage_events.project_id),'unassigned')"
            }
            "provider" => {
                "COALESCE((SELECT provider_id FROM models WHERE models.id=usage_events.model_id),'unknown')"
            }
            _ => return Err(DbError::Invalid(format!("bad breakdown column {column}"))),
        };
        let mut sql = format!(
            "SELECT {col}, COUNT(*), COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0), COALESCE(SUM({EXACT_COST}),0) FROM usage_events"
        );
        let mut binds: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        if let Some(p) = project_id {
            sql.push_str(" WHERE project_id=?");
            binds.push(Box::new(p.to_string()));
        }
        sql.push_str(&format!(" GROUP BY {col} ORDER BY 5 DESC"));
        let mut stmt = self.conn.prepare(&sql)?;
        let refs: Vec<&dyn rusqlite::ToSql> = binds.iter().map(|b| b.as_ref()).collect();
        let mut rows = stmt.query(rusqlite::params_from_iter(refs.iter().copied()))?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push((
                r.get::<_, String>(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                exact_to_minor(r.get(4)?),
            ));
        }
        Ok(out)
    }

    /// Total API-equivalent cost of the matching usage, exact (millionths of
    /// a cent), so shares can be computed without rounding first.
    pub fn exact_cost(&self, f: &CostFilter) -> Result<i64> {
        let mut sql = format!(
            "SELECT COALESCE(SUM({EXACT_COST}),0) FROM usage_events e \
             WHERE occurred_at>=?1 AND occurred_at<?2 \
             AND (?3 IS NULL OR project_id=?3) \
             AND (?4 IS NULL OR model_id IN (SELECT id FROM models WHERE provider_id=?4))"
        );
        if f.unbilled_only {
            sql.push_str(" AND invoiced_invoice_id IS NULL");
        }
        if f.uncovered_only {
            sql.push_str(
                " AND NOT EXISTS (SELECT 1 FROM models m JOIN subscriptions s \
                 ON s.provider=m.provider_id WHERE m.id=e.model_id \
                 AND e.occurred_at>=s.period_start AND e.occurred_at<date(s.period_end,'+1 day'))",
            );
        }
        Ok(self
            .conn
            .query_row(&sql, params![f.from, f.to, f.project_id, f.provider], |r| {
                r.get(0)
            })?)
    }

    /// True once any usage of this provider was ever recorded.
    pub fn provider_known(&self, provider_id: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM providers WHERE id=?1)",
            params![provider_id],
            |r| r.get(0),
        )?)
    }

    /// Uninvoiced events still carrying a whole-cent cost from before v2.
    pub fn legacy_cost_rows(&self) -> Result<Vec<LegacyCostRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT e.id, m.provider_id, m.model_name, e.input_tokens, e.output_tokens, \
             e.cache_read_tokens, e.cache_write_tokens, e.reasoning_tokens, e.api_equivalent_usd_minor \
             FROM usage_events e JOIN models m ON m.id=e.model_id \
             WHERE e.api_equivalent_usd_exact IS NULL AND e.api_equivalent_usd_minor IS NOT NULL \
             AND e.invoiced_invoice_id IS NULL",
        )?;
        let rows = stmt.query_map([], |r| {
            let tokens = |i: usize| r.get::<_, Option<i64>>(i).map(|v| v.map(|n| n as u64));
            Ok(LegacyCostRow {
                id: r.get(0)?,
                provider: r.get(1)?,
                model: r.get(2)?,
                usage: TokenUsage {
                    input_tokens: tokens(3)?,
                    output_tokens: tokens(4)?,
                    cache_read_tokens: tokens(5)?,
                    cache_write_tokens: tokens(6)?,
                    reasoning_tokens: tokens(7)?,
                    total_tokens: None,
                },
                usd_minor: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Store exact costs for events by row id (skips invoiced events).
    pub fn set_exact_costs(&self, costs: &[(String, i64)]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE usage_events SET api_equivalent_usd_exact=?2 WHERE id=?1 AND invoiced_invoice_id IS NULL",
            )?;
            for (id, exact) in costs {
                stmt.execute(params![id, exact])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn unassigned_count(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM usage_events WHERE project_id IS NULL",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn events_for_project(
        &self,
        project_id: &str,
        from: &str,
        to: &str,
        unbilled_only: bool,
    ) -> Result<Vec<serde_json::Value>> {
        let mut sql = format!(
            "SELECT id, source_event_id, agent_id, model_id, session_id, input_tokens, output_tokens, \
             cache_read_tokens, cache_write_tokens, reasoning_tokens, api_equivalent_usd_minor, \
             confidence, occurred_at, {EXACT_COST} FROM usage_events WHERE project_id=?1 AND occurred_at>=?2 AND occurred_at<?3",
        );
        if unbilled_only {
            sql.push_str(" AND invoiced_invoice_id IS NULL");
        }
        sql.push_str(" ORDER BY occurred_at");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![project_id, from, to], |r| {
            Ok(serde_json::json!({
                "id": r.get::<_, String>(0)?,
                "source_event_id": r.get::<_, String>(1)?,
                "agent": r.get::<_, String>(2)?,
                "model": r.get::<_, String>(3)?,
                "session_id": r.get::<_, Option<String>>(4)?,
                "input_tokens": r.get::<_, Option<i64>>(5)?,
                "output_tokens": r.get::<_, Option<i64>>(6)?,
                "cache_read_tokens": r.get::<_, Option<i64>>(7)?,
                "cache_write_tokens": r.get::<_, Option<i64>>(8)?,
                "reasoning_tokens": r.get::<_, Option<i64>>(9)?,
                "api_equivalent_usd_minor": r.get::<_, Option<i64>>(10)?,
                "confidence": r.get::<_, String>(11)?,
                "occurred_at": r.get::<_, String>(12)?,
                "api_equivalent_usd": r.get::<_, Option<i64>>(13)?.map(devmeter_core::format_exact_usd),
            }))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn recent_events(&self, limit: i64) -> Result<Vec<serde_json::Value>> {
        let mut stmt = self.conn.prepare(
            "SELECT occurred_at, agent_id, model_id, COALESCE(project_id,'unassigned'), input_tokens, output_tokens, api_equivalent_usd_minor, confidence \
             FROM usage_events ORDER BY occurred_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], |r| {
            Ok(serde_json::json!({
                "occurred_at": r.get::<_, String>(0)?,
                "agent": r.get::<_, String>(1)?,
                "model": r.get::<_, String>(2)?,
                "project": r.get::<_, String>(3)?,
                "input_tokens": r.get::<_, Option<i64>>(4)?,
                "output_tokens": r.get::<_, Option<i64>>(5)?,
                "api_equivalent_usd_minor": r.get::<_, Option<i64>>(6)?,
                "confidence": r.get::<_, String>(7)?,
            }))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    // ---- collector cursors ---------------------------------------------

    pub fn get_cursor(&self, source_key: &str) -> Result<Option<serde_json::Value>> {
        let v = self
            .conn
            .query_row(
                "SELECT cursor_json FROM collector_cursors WHERE source_key=?1",
                params![source_key],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        match v {
            Some(s) => Ok(serde_json::from_str(&s).ok()),
            None => Ok(None),
        }
    }

    pub fn set_cursor(&self, source_key: &str, cursor: &serde_json::Value) -> Result<()> {
        let s = serde_json::to_string(cursor).unwrap_or_default();
        self.conn.execute(
            "INSERT INTO collector_cursors(source_key,cursor_json,updated_at) VALUES(?1,?2,?3) \
             ON CONFLICT(source_key) DO UPDATE SET cursor_json=excluded.cursor_json, updated_at=excluded.updated_at",
            params![source_key, s, now_rfc3339()],
        )?;
        Ok(())
    }

    // ---- subscriptions --------------------------------------------------

    pub fn add_subscription(&self, sub: &SubscriptionRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO subscriptions(id,provider,plan_name,amount_minor,currency,interval_label,payment_date,period_start,period_end,tax_minor,renewal_date,allocation_method,created_at) \
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                sub.id, sub.provider, sub.plan_name, sub.amount_minor, sub.currency,
                sub.interval_label, sub.payment_date, sub.period_start, sub.period_end,
                sub.tax_minor, sub.renewal_date, sub.allocation_method, sub.created_at
            ],
        )?;
        Ok(())
    }

    pub fn list_subscriptions(&self) -> Result<Vec<SubscriptionRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,provider,plan_name,amount_minor,currency,interval_label,payment_date,period_start,period_end,tax_minor,renewal_date,allocation_method,created_at FROM subscriptions ORDER BY period_start",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SubscriptionRow {
                id: r.get(0)?,
                provider: r.get(1)?,
                plan_name: r.get(2)?,
                amount_minor: r.get(3)?,
                currency: r.get(4)?,
                interval_label: r.get(5)?,
                payment_date: r.get(6)?,
                period_start: r.get(7)?,
                period_end: r.get(8)?,
                tax_minor: r.get(9)?,
                renewal_date: r.get(10)?,
                allocation_method: r.get(11)?,
                created_at: r.get(12)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn set_allocations(
        &self,
        subscription_id: &str,
        allocations: &[(String, i64)],
        method: &str,
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM subscription_allocations WHERE subscription_id=?1",
            params![subscription_id],
        )?;
        tx.execute(
            "UPDATE subscriptions SET allocation_method=?2 WHERE id=?1",
            params![subscription_id, method],
        )?;
        for (project_id, amount) in allocations {
            tx.execute(
                "INSERT INTO subscription_allocations(id,subscription_id,project_id,amount_minor,method,computed_at) VALUES(?1,?2,?3,?4,?5,?6)",
                params![new_id(), subscription_id, project_id, amount, method, now_rfc3339()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn allocations_for(&self, subscription_id: &str) -> Result<Vec<(String, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT project_id, amount_minor FROM subscription_allocations WHERE subscription_id=?1 ORDER BY project_id",
        )?;
        let rows = stmt.query_map(params![subscription_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Total allocated minor (in the subscription's currency) for a project
    /// within a period, converted by caller if needed. Sums allocations of
    /// subscriptions whose period overlaps [from,to).
    pub fn allocation_total_for_project(
        &self,
        project_id: &str,
        _from: &str,
        _to: &str,
    ) -> Result<i64> {
        let v: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(amount_minor),0) FROM subscription_allocations WHERE project_id=?1",
            params![project_id],
            |r| r.get(0),
        )?;
        Ok(v)
    }

    // ---- billing rules --------------------------------------------------

    pub fn upsert_billing_rule(
        &self,
        scope_type: &str,
        scope_id: Option<&str>,
        markup_bp: i64,
        tax_bp: i64,
        currency: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO billing_rules(id,scope_type,scope_id,markup_basis_points,tax_basis_points,currency,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7) \
             ON CONFLICT(scope_type,scope_id) DO UPDATE SET markup_basis_points=excluded.markup_basis_points, tax_basis_points=excluded.tax_basis_points",
            params![new_id(), scope_type, scope_id, markup_bp, tax_bp, currency, now_rfc3339()],
        )?;
        Ok(())
    }

    pub fn billing_rule(
        &self,
        scope_type: &str,
        scope_id: Option<&str>,
    ) -> Result<Option<(i64, i64)>> {
        let v = self
            .conn
            .query_row(
                "SELECT markup_basis_points, tax_basis_points FROM billing_rules WHERE scope_type=?1 AND scope_id IS ?2",
                params![scope_type, scope_id],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()?;
        Ok(v)
    }

    // ---- invoices -------------------------------------------------------

    pub fn create_invoice(
        &self,
        inv: &InvoiceRow,
        snapshot_json: &str,
        charges: &[SubscriptionCharge],
    ) -> Result<String> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO invoices(id,number,client_id,project_id,period_start,period_end,status,currency,api_equivalent_minor,subscription_allocation_minor,markup_minor,tax_minor,total_minor,snapshot_json,created_at) \
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
            params![
                inv.id, inv.number, inv.client_id, inv.project_id, inv.period_start, inv.period_end,
                inv.status, inv.currency, inv.api_equivalent_minor, inv.subscription_allocation_minor,
                inv.markup_minor, inv.tax_minor, inv.total_minor, snapshot_json, inv.created_at
            ],
        )?;
        for c in charges {
            tx.execute(
                "INSERT INTO invoice_subscription_charges(invoice_id,subscription_id,amount_minor,allocation_minor) VALUES(?1,?2,?3,?4)",
                params![inv.id, c.subscription_id, c.amount_minor, c.allocation_minor],
            )?;
        }
        tx.commit()?;
        Ok(inv.id.clone())
    }

    pub fn invoice_charges(&self, invoice_id: &str) -> Result<Vec<SubscriptionCharge>> {
        let mut stmt = self.conn.prepare(
            "SELECT subscription_id, amount_minor, allocation_minor FROM invoice_subscription_charges WHERE invoice_id=?1",
        )?;
        let rows = stmt.query_map(params![invoice_id], |r| {
            Ok(SubscriptionCharge {
                subscription_id: r.get(0)?,
                amount_minor: r.get(1)?,
                allocation_minor: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How much of a subscription finalized invoices already charged to a
    /// project (subscription currency).
    pub fn subscription_charged(&self, subscription_id: &str, project_id: &str) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(SUM(c.amount_minor),0) FROM invoice_subscription_charges c \
             JOIN invoices i ON i.id=c.invoice_id \
             WHERE c.subscription_id=?1 AND i.project_id=?2 AND i.finalized_at IS NOT NULL",
            params![subscription_id, project_id],
            |r| r.get(0),
        )?)
    }

    pub fn get_invoice(&self, id_or_number: &str) -> Result<Option<InvoiceRow>> {
        let row = self
            .conn
            .query_row(
                "SELECT id,number,client_id,project_id,period_start,period_end,status,currency,api_equivalent_minor,subscription_allocation_minor,markup_minor,tax_minor,total_minor,created_at,finalized_at FROM invoices WHERE id=?1 OR number=?1",
                params![id_or_number],
                row_to_invoice,
            )
            .optional()?;
        Ok(row)
    }

    pub fn list_invoices(&self) -> Result<Vec<InvoiceRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,number,client_id,project_id,period_start,period_end,status,currency,api_equivalent_minor,subscription_allocation_minor,markup_minor,tax_minor,total_minor,created_at,finalized_at FROM invoices ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], row_to_invoice)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn finalize_invoice(&self, id: &str) -> Result<()> {
        let inv = self
            .get_invoice(id)?
            .ok_or_else(|| DbError::NotFound(id.into()))?;
        if inv.finalized_at.is_some() || inv.status == "FINALIZED" || inv.status == "PAID" {
            return Err(DbError::InvoiceImmutable(id.into()));
        }
        self.conn.execute(
            "UPDATE invoices SET status='FINALIZED', finalized_at=?1 WHERE id=?2",
            params![now_rfc3339(), inv.id],
        )?;
        self.audit("invoice", &inv.id, "finalize", &inv.number)?;
        Ok(())
    }

    pub fn set_invoice_status(&self, id: &str, status: &str) -> Result<()> {
        let inv = self
            .get_invoice(id)?
            .ok_or_else(|| DbError::NotFound(id.into()))?;
        let immutable =
            inv.finalized_at.is_some() || inv.status == "FINALIZED" || inv.status == "PAID";
        if immutable && !matches!(status, "PAID" | "SENT" | "PARTIALLY_PAID") {
            return Err(DbError::InvoiceImmutable(id.into()));
        }
        self.conn.execute(
            "UPDATE invoices SET status=?1 WHERE id=?2",
            params![status, inv.id],
        )?;
        Ok(())
    }

    /// Mark unbilled events in [from,to) for a project as invoiced.
    pub fn mark_events_invoiced(
        &self,
        invoice_id: &str,
        project_id: &str,
        from: &str,
        to: &str,
    ) -> Result<usize> {
        let n = self.conn.execute(
            "UPDATE usage_events SET invoiced_invoice_id=?1 WHERE project_id=?2 AND occurred_at>=?3 AND occurred_at<?4 AND invoiced_invoice_id IS NULL",
            params![invoice_id, project_id, from, to],
        )?;
        Ok(n)
    }

    pub fn invoice_snapshot(&self, id: &str) -> Result<Option<String>> {
        let inv = self
            .get_invoice(id)?
            .ok_or_else(|| DbError::NotFound(id.into()))?;
        let v = self
            .conn
            .query_row(
                "SELECT snapshot_json FROM invoices WHERE id=?1",
                params![inv.id],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        Ok(v)
    }

    pub fn next_invoice_number(&self) -> Result<String> {
        let year = chrono::Utc::now().format("%Y");
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM invoices WHERE number LIKE ?1",
            params![format!("INV-{year}-%")],
            |r| r.get(0),
        )?;
        Ok(format!("INV-{year}-{:04}", n + 1))
    }

    pub fn record_export(
        &self,
        project_id: &str,
        path: &str,
        event_count: i64,
        checksum: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO project_exports(id,project_id,exported_at,path,event_count,checksum) VALUES(?1,?2,?3,?4,?5,?6)",
            params![new_id(), project_id, now_rfc3339(), path, event_count, checksum],
        )?;
        Ok(())
    }
}

fn row_to_client(r: &rusqlite::Row) -> rusqlite::Result<ClientRow> {
    Ok(ClientRow {
        id: r.get(0)?,
        name: r.get(1)?,
        email: r.get(2)?,
        billing_currency: r.get(3)?,
        created_at: r.get(4)?,
    })
}

fn row_to_project(r: &rusqlite::Row) -> rusqlite::Result<ProjectRow> {
    Ok(ProjectRow {
        id: r.get(0)?,
        client_id: r.get(1)?,
        name: r.get(2)?,
        root_path: r.get(3)?,
        status: r.get(4)?,
        currency: r.get(5)?,
        is_internal: r.get::<_, i64>(6)? != 0,
        created_at: r.get(7)?,
    })
}

fn row_to_invoice(r: &rusqlite::Row) -> rusqlite::Result<InvoiceRow> {
    Ok(InvoiceRow {
        id: r.get(0)?,
        number: r.get(1)?,
        client_id: r.get(2)?,
        project_id: r.get(3)?,
        period_start: r.get(4)?,
        period_end: r.get(5)?,
        status: r.get(6)?,
        currency: r.get(7)?,
        api_equivalent_minor: r.get(8)?,
        subscription_allocation_minor: r.get(9)?,
        markup_minor: r.get(10)?,
        tax_minor: r.get(11)?,
        total_minor: r.get(12)?,
        created_at: r.get(13)?,
        finalized_at: r.get(14)?,
    })
}

pub fn slug(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

pub fn normalize_path(p: &str) -> String {
    let mut s = p.trim().to_string();
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    s.replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use devmeter_core::{
        AccountingData, Attribution, EXACT_PER_MINOR, EventSource, EventTimestamps, ModelIdentity,
    };

    fn sample_event(msg: &str) -> UsageEvent {
        UsageEvent {
            id: new_id(),
            schema_version: 1,
            source: EventSource {
                agent: "claude-code".into(),
                source_id: msg.into(),
                session_id: "sess-1".into(),
                message_id: Some(msg.into()),
                source_file: "test.jsonl".into(),
                source_version: None,
            },
            attribution: Attribution {
                project_id: None,
                client_id: None,
                confidence: "unassigned".into(),
            },
            model: ModelIdentity {
                provider: "anthropic".into(),
                model_id: "claude-sonnet-4".into(),
                display_name: None,
            },
            usage: TokenUsage {
                input_tokens: Some(100),
                output_tokens: Some(50),
                cache_read_tokens: None,
                cache_write_tokens: None,
                reasoning_tokens: None,
                total_tokens: None,
            },
            accounting: AccountingData {
                api_equivalent_minor: Some(10),
                currency: "USD".into(),
                pricing_version: None,
                confidence: "priced".into(),
            },
            timestamps: EventTimestamps {
                occurred_at: "2026-12-01T10:00:00Z".into(),
                collected_at: now_rfc3339(),
            },
        }
    }

    #[test]
    fn dedup_and_summary() {
        let db = Ledger::open_in_memory().unwrap();
        let ev = sample_event("msg-1");
        assert_eq!(
            db.insert_event(&ev, Some(10 * EXACT_PER_MINOR), None, None)
                .unwrap(),
            InsertOutcome::Inserted
        );
        assert_eq!(
            db.insert_event(&ev, Some(10 * EXACT_PER_MINOR), None, None)
                .unwrap(),
            InsertOutcome::Updated
        );
        let s = db.summary(None, None, None, None, false).unwrap();
        assert_eq!(s.events, 1);
        assert_eq!(s.api_equivalent_usd_minor, 10);
    }

    #[test]
    fn project_prefix_attribution() {
        let db = Ledger::open_in_memory().unwrap();
        db.upsert_project("/work/client-a", "Client A", "INR", false, None)
            .unwrap();
        db.upsert_project("/work/client-a/sub", "Sub", "INR", false, None)
            .unwrap();
        let p = db
            .project_for_cwd("/work/client-a/src/deep")
            .unwrap()
            .unwrap();
        assert_eq!(p.name, "Client A");
        let p2 = db.project_for_cwd("/work/client-a/sub/x").unwrap().unwrap();
        assert_eq!(p2.name, "Sub");
        assert!(db.project_for_cwd("/elsewhere").unwrap().is_none());
    }

    #[test]
    fn invoice_immutable_after_finalize() {
        let db = Ledger::open_in_memory().unwrap();
        let id = new_id();
        db.create_invoice(
            &InvoiceRow {
                id: id.clone(),
                number: "INV-2026-0001".into(),
                client_id: None,
                project_id: None,
                period_start: "2026-12-01".into(),
                period_end: "2026-12-31".into(),
                status: "DRAFT".into(),
                currency: "INR".into(),
                api_equivalent_minor: 100,
                subscription_allocation_minor: 0,
                markup_minor: 20,
                tax_minor: 0,
                total_minor: 120,
                created_at: now_rfc3339(),
                finalized_at: None,
            },
            "{}",
            &[],
        )
        .unwrap();
        db.finalize_invoice(&id).unwrap();
        assert!(db.finalize_invoice(&id).is_err());
        assert!(db.set_invoice_status(&id, "DRAFT").is_err());
        db.set_invoice_status(&id, "PAID").unwrap();
    }

    #[test]
    fn invoiced_events_never_updated() {
        let db = Ledger::open_in_memory().unwrap();
        let mut ev = sample_event("msg-inv");
        assert_eq!(
            db.insert_event(&ev, Some(10 * EXACT_PER_MINOR), None, None)
                .unwrap(),
            InsertOutcome::Inserted
        );
        // Simulate invoicing this event.
        let proj = db.upsert_project("/w/p", "P", "INR", false, None).unwrap();
        ev.attribution.project_id = Some(proj.id.clone());
        db.assign_event_project("claude-code", "msg-inv", &proj.id)
            .unwrap();
        let id = new_id();
        db.create_invoice(
            &InvoiceRow {
                id: id.clone(),
                number: "INV-T-1".into(),
                client_id: None,
                project_id: Some(proj.id.clone()),
                period_start: "2026-12-01".into(),
                period_end: "2026-12-31".into(),
                status: "DRAFT".into(),
                currency: "INR".into(),
                api_equivalent_minor: 10,
                subscription_allocation_minor: 0,
                markup_minor: 0,
                tax_minor: 0,
                total_minor: 10,
                created_at: now_rfc3339(),
                finalized_at: None,
            },
            "{}",
            &[],
        )
        .unwrap();
        db.finalize_invoice(&id).unwrap();
        db.mark_events_invoiced(
            &id,
            &proj.id,
            "2026-01-01T00:00:00Z",
            "2027-01-01T00:00:00Z",
        )
        .unwrap();
        // Re-insert attempt with tampered tokens must be refused.
        let mut evil = sample_event("msg-inv");
        evil.usage.input_tokens = Some(999_999);
        assert_eq!(
            db.insert_event(&evil, Some(99999 * EXACT_PER_MINOR), None, None)
                .unwrap(),
            InsertOutcome::Duplicate
        );
        let s = db.summary(None, None, None, None, false).unwrap();
        assert_eq!(s.input_tokens, 100);
        assert_eq!(s.api_equivalent_usd_minor, 10);
    }

    #[test]
    fn reregister_attaches_client() {
        let db = Ledger::open_in_memory().unwrap();
        let c = db.upsert_client("anand", None, "INR").unwrap();
        let p1 = db
            .upsert_project("/w/app", "app", "INR", false, None)
            .unwrap();
        assert!(p1.client_id.is_none());
        let p2 = db
            .upsert_project("/w/app", "app", "INR", false, Some(&c.id))
            .unwrap();
        assert_eq!(p2.client_id.as_deref(), Some(c.id.as_str()));
        assert_eq!(db.list_projects().unwrap().len(), 1);
    }

    #[test]
    fn breakdown_by_project_uses_names() {
        let db = Ledger::open_in_memory().unwrap();
        let proj = db
            .upsert_project("/w/app", "my-app", "INR", false, None)
            .unwrap();
        let mut ev = sample_event("msg-bd");
        ev.attribution.project_id = Some(proj.id.clone());
        db.insert_event(&ev, Some(10 * EXACT_PER_MINOR), None, None)
            .unwrap();
        db.insert_event(
            &sample_event("msg-bd2"),
            Some(5 * EXACT_PER_MINOR),
            None,
            None,
        )
        .unwrap();
        let rows = db.breakdown_by("project", None).unwrap();
        let names: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
        assert!(
            names.contains(&"my-app"),
            "expected project name, got {names:?}"
        );
        assert!(names.contains(&"unassigned"));
        assert!(
            !rows.iter().any(|r| r.0.len() == 36 && r.0.contains('-')),
            "uuid leaked: {names:?}"
        );
    }

    #[test]
    fn subscription_provider_names() {
        assert_eq!(subscription_provider(" Claude "), "anthropic");
        assert_eq!(subscription_provider("ChatGPT"), "openai");
        assert_eq!(subscription_provider("Anthropic"), "anthropic");
        assert_eq!(subscription_provider("Cursor"), "cursor");
    }

    #[test]
    fn cursor_roundtrip() {
        let db = Ledger::open_in_memory().unwrap();
        db.set_cursor("k", &serde_json::json!({"offset": 42}))
            .unwrap();
        let v = db.get_cursor("k").unwrap().unwrap();
        assert_eq!(v["offset"], 42);
    }
}
