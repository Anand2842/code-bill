//! OpenCode collector.
//!
//! Source format (verified against a real OpenCode database):
//! SQLite at `$XDG_DATA_HOME/opencode/opencode.db` or
//! `~/.local/share/opencode/opencode.db` (override: `DEVMETER_OPENCODE_DB`).
//! Tables: `session(id, project_id, directory, ...)` and
//! `message(id, session_id, time_created, data)` where `data` is JSON:
//! `{role, providerID, modelID, cost, tokens{total,input,output,reasoning,
//! cache{read,write}}, path{cwd,root}, time{created,completed}}`.
//!
//! Opened strictly read-only. Cursor is a (time_created, id) watermark.
//! If expected tables/columns are missing the collector reports an
//! unsupported schema and yields no events (never guesses).

use crate::*;
use devmeter_core::{
    AccountingData, Attribution, EventSource, EventTimestamps, ModelIdentity, SCHEMA_VERSION,
    TokenUsage, UsageEvent,
};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::path::PathBuf;

pub struct OpenCodeCollector;

impl OpenCodeCollector {
    pub fn new() -> Self {
        Self
    }

    pub fn candidate_dbs(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Ok(p) = std::env::var("DEVMETER_OPENCODE_DB") {
            if !p.is_empty() {
                out.push(PathBuf::from(p));
            }
        }
        if let Ok(x) = std::env::var("XDG_DATA_HOME") {
            if !x.is_empty() {
                out.push(PathBuf::from(x).join("opencode").join("opencode.db"));
            }
        }
        out.push(home_dir().join(".local/share/opencode/opencode.db"));
        out.push(home_dir().join(".config/opencode/opencode.db"));
        out
    }

    pub fn db_path(&self) -> Option<PathBuf> {
        self.candidate_dbs().into_iter().find(|p| p.is_file())
    }

    fn open_readonly(&self, path: &std::path::Path) -> Result<Connection> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| CollectorError::Io(format!("open {}: {e}", path.display())))?;
        conn.busy_timeout(std::time::Duration::from_millis(2000))
            .map_err(|e| CollectorError::Io(e.to_string()))?;
        Ok(conn)
    }

    fn validate_schema(&self, conn: &Connection) -> Result<()> {
        let table_ok = |name: &str| -> bool {
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                rusqlite::params![name],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)
            .unwrap_or(false)
        };
        if !table_ok("message") || !table_ok("session") {
            return Err(CollectorError::UnsupportedSchema(
                "opencode.db lacks message/session tables".into(),
            ));
        }
        for (table, cols) in [
            ("message", vec!["id", "session_id", "time_created", "data"]),
            ("session", vec!["id", "directory"]),
        ] {
            let mut stmt = conn
                .prepare(&format!("PRAGMA table_info({table})"))
                .map_err(|e| CollectorError::UnsupportedSchema(e.to_string()))?;
            let names: Vec<String> = stmt
                .query_map([], |r| r.get::<_, String>(1))
                .map_err(|e| CollectorError::UnsupportedSchema(e.to_string()))?
                .filter_map(|r| r.ok())
                .collect();
            for c in cols {
                if !names.iter().any(|n| n == c) {
                    return Err(CollectorError::UnsupportedSchema(format!(
                        "{table} missing column {c}"
                    )));
                }
            }
        }
        Ok(())
    }
}

impl UsageCollector for OpenCodeCollector {
    fn id(&self) -> &'static str {
        "opencode"
    }
    fn display_name(&self) -> &'static str {
        "OpenCode"
    }

    fn detect(&self) -> Result<DetectionResult> {
        match self.db_path() {
            Some(p) => {
                let count = self
                    .open_readonly(&p)
                    .and_then(|c| {
                        c.query_row("SELECT COUNT(*) FROM session", [], |r| r.get::<_, i64>(0))
                            .map_err(|e| CollectorError::Io(e.to_string()))
                    })
                    .unwrap_or(0);
                Ok(DetectionResult {
                    agent_id: self.id().into(),
                    detected: true,
                    version: None,
                    data_dir: p.parent().map(|x| x.to_path_buf()),
                    source_count: 1,
                    note: format!("{} sessions in {}", count, p.display()),
                })
            }
            None => Ok(DetectionResult {
                agent_id: self.id().into(),
                detected: false,
                version: None,
                data_dir: None,
                source_count: 0,
                note: "opencode.db not found in standard locations".into(),
            }),
        }
    }

    fn discover_sources(&self) -> Result<Vec<UsageSource>> {
        Ok(self
            .db_path()
            .map(|p| UsageSource {
                agent: self.id().into(),
                key: p.to_string_lossy().into_owned(),
                path: p,
                kind: "sqlite".into(),
            })
            .into_iter()
            .collect())
    }

    fn collect(
        &self,
        source: &UsageSource,
        cursor: Option<&Value>,
        attribute: AttributionFn,
    ) -> Result<CollectionResult> {
        let conn = self.open_readonly(&source.path)?;
        self.validate_schema(&conn)?;
        let after_time: i64 = cursor
            .and_then(|c| c.get("time_created"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let after_id = cursor
            .and_then(|c| c.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        // Overlap window: OpenCode creates assistant message rows with zero
        // tokens and finalizes them in place seconds later. Re-reading the
        // last 10 minutes (ledger upsert makes this safe) picks up those
        // finalizations instead of freezing zeros.
        const OVERLAP_MS: i64 = 600_000;
        let (query_time, query_id) = if after_time > OVERLAP_MS {
            (after_time - OVERLAP_MS, String::new())
        } else {
            (after_time, after_id.clone())
        };

        let mut stmt = conn
            .prepare(
                "SELECT m.id, m.session_id, m.time_created, m.data, s.directory \
                 FROM message m JOIN session s ON s.id = m.session_id \
                 WHERE (m.time_created > ?1 OR (m.time_created = ?1 AND m.id > ?2)) \
                 ORDER BY m.time_created ASC, m.id ASC LIMIT 20000",
            )
            .map_err(|e| CollectorError::Io(e.to_string()))?;
        let rows = stmt
            .query_map(rusqlite::params![query_time, query_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .map_err(|e| CollectorError::Io(e.to_string()))?;

        let mut events = Vec::new();
        let mut skipped = 0usize;
        let mut last_time = after_time;
        let mut last_id = after_id.clone();
        for row in rows {
            let (mid, session_id, time_created, data, directory) =
                row.map_err(|e| CollectorError::Io(e.to_string()))?;
            last_time = time_created;
            last_id = mid.clone();
            match parse_message(
                &mid,
                &session_id,
                time_created,
                &data,
                &directory,
                source,
                attribute,
            ) {
                Ok(Some(ev)) => events.push(ev),
                Ok(None) => {}
                Err(_) => skipped += 1,
            }
        }
        Ok(CollectionResult {
            events,
            cursor: serde_json::json!({ "time_created": last_time, "id": last_id }),
            skipped_malformed: skipped,
            note: String::new(),
        })
    }

    fn health_check(&self) -> Result<CollectorHealth> {
        match self.db_path() {
            None => Ok(CollectorHealth {
                agent_id: self.id().into(),
                ok: false,
                detail: "opencode.db not found".into(),
            }),
            Some(p) => {
                let conn = self.open_readonly(&p)?;
                match self.validate_schema(&conn) {
                    Ok(()) => Ok(CollectorHealth {
                        agent_id: self.id().into(),
                        ok: true,
                        detail: format!("schema ok: {}", p.display()),
                    }),
                    Err(e) => Ok(CollectorHealth {
                        agent_id: self.id().into(),
                        ok: false,
                        detail: e.to_string(),
                    }),
                }
            }
        }
    }
}

fn parse_message(
    mid: &str,
    session_id: &str,
    time_created_ms: i64,
    data: &str,
    session_directory: &str,
    source: &UsageSource,
    attribute: AttributionFn,
) -> std::result::Result<Option<UsageEvent>, CollectorError> {
    let v: Value = match serde_json::from_str(data) {
        Ok(v) => v,
        Err(_) => return Ok(None),
    };
    if v.get("role").and_then(|r| r.as_str()) != Some("assistant") {
        return Ok(None);
    }
    let tokens = match v.get("tokens") {
        Some(t) => t.clone(),
        None => return Ok(None),
    };
    let cache = tokens.get("cache").cloned().unwrap_or(Value::Null);
    let get = |o: &Value, k: &str| o.get(k).and_then(|n| n.as_u64());
    let model_id = v
        .get("modelID")
        .and_then(|m| m.as_str())
        .unwrap_or("unknown")
        .to_string();
    let provider = v
        .get("providerID")
        .and_then(|p| p.as_str())
        .unwrap_or("unknown")
        .to_string();
    let cwd = v
        .pointer("/path/cwd")
        .and_then(|c| c.as_str())
        .unwrap_or(session_directory)
        .to_string();
    let (project_id, client_id, confidence) = match attribute(&cwd) {
        Some((pid, cid)) => (Some(pid), cid, "cwd".into()),
        None => (None, None, "unassigned".into()),
    };
    let occurred_at = epoch_ms_to_rfc3339(time_created_ms);
    Ok(Some(UsageEvent {
        id: format!("{}:{}", source.agent, mid),
        schema_version: SCHEMA_VERSION,
        source: EventSource {
            agent: source.agent.clone(),
            source_id: mid.to_string(),
            session_id: session_id.to_string(),
            message_id: Some(mid.to_string()),
            source_file: source.path.to_string_lossy().into_owned(),
            source_version: None,
        },
        attribution: Attribution {
            project_id,
            client_id,
            confidence,
        },
        model: ModelIdentity {
            provider,
            model_id,
            display_name: None,
        },
        usage: TokenUsage {
            input_tokens: get(&tokens, "input"),
            output_tokens: get(&tokens, "output"),
            cache_read_tokens: get(&cache, "read"),
            cache_write_tokens: get(&cache, "write"),
            reasoning_tokens: get(&tokens, "reasoning"),
            total_tokens: get(&tokens, "total"),
        },
        accounting: AccountingData {
            api_equivalent_minor: None,
            currency: "USD".into(),
            pricing_version: None,
            confidence: "unpriced".into(),
        },
        timestamps: EventTimestamps {
            occurred_at,
            collected_at: collected_now(),
        },
    }))
}

pub fn epoch_ms_to_rfc3339(ms: i64) -> String {
    use chrono::TimeZone;
    match chrono::Utc.timestamp_millis_opt(ms) {
        chrono::LocalResult::Single(dt) => dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_message_data() {
        let src = UsageSource {
            agent: "opencode".into(),
            key: "k".into(),
            path: PathBuf::from("/tmp/opencode.db"),
            kind: "sqlite".into(),
        };
        let data = r#"{"role":"assistant","providerID":"anthropic","modelID":"claude-sonnet-4-5","cost":0.0123,"tokens":{"total":11469,"input":65,"output":79,"reasoning":0,"cache":{"read":510,"write":10815}},"path":{"cwd":"/work/app","root":"/work/app"},"time":{"created":1774106655432}}"#;
        let ev = parse_message(
            "msg_1",
            "ses_1",
            1774106655432,
            data,
            "/work/app",
            &src,
            &|_| None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(ev.model.provider, "anthropic");
        assert_eq!(ev.usage.cache_write_tokens, Some(10815));
        assert_eq!(ev.usage.cache_read_tokens, Some(510));
        assert!(!ev.timestamps.occurred_at.is_empty());

        let user = r#"{"role":"user","tokens":{"input":1}}"#;
        assert!(
            parse_message("m2", "s", 0, user, "/x", &src, &|_| None)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn readonly_fixture_db_roundtrip() {
        let dir = std::env::temp_dir().join(format!("devmeter-oc-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dbp = dir.join("opencode.db");
        let _ = std::fs::remove_file(&dbp);
        {
            let c = Connection::open(&dbp).unwrap();
            c.execute_batch(
                "CREATE TABLE session(id TEXT PRIMARY KEY, directory TEXT NOT NULL);
                 CREATE TABLE message(id TEXT PRIMARY KEY, session_id TEXT NOT NULL, time_created INTEGER NOT NULL, data TEXT NOT NULL);",
            )
            .unwrap();
            c.execute("INSERT INTO session VALUES('ses_1','/work/app')", [])
                .unwrap();
            c.execute(
                "INSERT INTO message VALUES('msg_1','ses_1',1700000000000,?1)",
                rusqlite::params![r#"{"role":"assistant","providerID":"openai","modelID":"gpt-5","tokens":{"input":100,"output":50,"reasoning":0,"cache":{"read":10,"write":0}},"path":{"cwd":"/work/app"}}"#],
            )
            .unwrap();
        }
        let col = OpenCodeCollector::new();
        unsafe { std::env::set_var("DEVMETER_OPENCODE_DB", &dbp) };
        let srcs = col.discover_sources().unwrap();
        assert_eq!(srcs.len(), 1);
        let res = col.collect(&srcs[0], None, &|_| None).unwrap();
        assert_eq!(res.events.len(), 1);
        assert_eq!(res.events[0].usage.input_tokens, Some(100));
        // second collect re-reads the overlap window (by design: picks up
        // in-place finalizations); the ledger upserts, so no double count.
        // The fixture timestamp (2023) is older than the overlap window
        // start computation allows... watermark 1700000000000 > OVERLAP, so
        // the window re-reads it exactly once more.
        let res2 = col.collect(&srcs[0], Some(&res.cursor), &|_| None).unwrap();
        assert_eq!(res2.events.len(), 1);
        assert_eq!(
            res2.events[0].source.message_id.as_deref(),
            res.events[0].source.message_id.as_deref()
        );
        unsafe { std::env::remove_var("DEVMETER_OPENCODE_DB") };
        let _ = std::fs::remove_dir_all(&dir);
    }
}
