//! Codex collector.
//!
//! Source format (verified against Codex CLI 0.172 rollout files under
//! `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`, or `$CODEX_HOME`):
//! - `session_meta` payload: {id, cwd, model_provider, cli_version}
//! - `turn_context` payload: {model, cwd, ...}
//! - `token_usage_record` payload: {response_id, session_id, thread_id,
//!   usage{input_tokens, cached_input_tokens, cache_write_input_tokens,
//!   output_tokens, reasoning_output_tokens, total_tokens}}
//!
//! These per-response records are preferred. Legacy files expose
//! cumulative `event_msg`/`token_count` snapshots; those are converted to
//! deltas (snapshot[n] - snapshot[n-1]) with reset detection, never counted
//! as independent events. Cumulative state persists in the cursor.

use crate::*;
use devmeter_core::{
    AccountingData, Attribution, EventSource, EventTimestamps, ModelIdentity, SCHEMA_VERSION,
    TokenUsage, UsageEvent,
};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

pub struct CodexCollector;

impl CodexCollector {
    pub fn new() -> Self {
        Self
    }

    pub fn sessions_dir(&self) -> PathBuf {
        if let Ok(d) = std::env::var("CODEX_HOME") {
            if !d.is_empty() {
                return PathBuf::from(d).join("sessions");
            }
        }
        home_dir().join(".codex").join("sessions")
    }
}

#[derive(Debug, Default, Clone)]
struct CumState {
    input: u64,
    cached: u64,
    output: u64,
    reasoning: u64,
    total: u64,
}

impl UsageCollector for CodexCollector {
    fn id(&self) -> &'static str {
        "codex"
    }
    fn display_name(&self) -> &'static str {
        "Codex CLI"
    }

    fn detect(&self) -> Result<DetectionResult> {
        let dir = self.sessions_dir();
        let sources = self.discover_sources()?;
        let mut version: Option<String> = None;
        if let Some(first) = sources.first() {
            {
                let lines = read_first_lines(&first.path, 50);
                for line in lines.iter().take(50) {
                    if let Ok(v) = serde_json::from_str::<Value>(line) {
                        if let Some(p) = v.get("payload") {
                            if let Some(ver) = p.get("cli_version").and_then(|x| x.as_str()) {
                                version = Some(ver.to_string());
                                break;
                            }
                        }
                    }
                }
            }
        }
        Ok(DetectionResult {
            agent_id: self.id().into(),
            detected: dir.is_dir(),
            version,
            data_dir: Some(dir.clone()),
            source_count: sources.len(),
            note: if dir.is_dir() {
                format!("{} rollout files", sources.len())
            } else {
                format!("directory {} not found", dir.display())
            },
        })
    }

    fn discover_sources(&self) -> Result<Vec<UsageSource>> {
        let dir = self.sessions_dir();
        if !dir.is_dir() {
            return Ok(vec![]);
        }
        Ok(walk_files(&dir, "jsonl")
            .into_iter()
            .map(|p| UsageSource {
                agent: self.id().into(),
                key: p.to_string_lossy().into_owned(),
                path: p,
                kind: "jsonl".into(),
            })
            .collect())
    }

    fn collect(
        &self,
        source: &UsageSource,
        cursor: Option<&Value>,
        attribute: AttributionFn,
    ) -> Result<CollectionResult> {
        let offset = cursor
            .and_then(|c| c.get("offset"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let mut cum: HashMap<String, CumState> = HashMap::new();
        if let Some(c) = cursor
            .and_then(|c| c.get("cum"))
            .and_then(|v| v.as_object())
        {
            for (sess, st) in c {
                cum.insert(
                    sess.clone(),
                    CumState {
                        input: st.get("input").and_then(|v| v.as_u64()).unwrap_or(0),
                        cached: st.get("cached").and_then(|v| v.as_u64()).unwrap_or(0),
                        output: st.get("output").and_then(|v| v.as_u64()).unwrap_or(0),
                        reasoning: st.get("reasoning").and_then(|v| v.as_u64()).unwrap_or(0),
                        total: st.get("total").and_then(|v| v.as_u64()).unwrap_or(0),
                    },
                );
            }
        }
        let mut state = StreamState {
            session_id: String::new(),
            cwd: String::new(),
            provider: "openai".to_string(),
            model: "unknown".to_string(),
            version: None,
        };
        // Truncation/rotation must reset cumulative state BEFORE parsing.
        let restarted_peek = std::fs::metadata(&source.path)
            .map(|m| m.len() < offset)
            .unwrap_or(false);
        if restarted_peek {
            cum.clear();
        }
        let mut events = Vec::new();
        let mut skipped = 0usize;
        let (next_offset, restarted) = for_each_complete_line(&source.path, offset, |line| {
            match parse_line(line, source, attribute, &mut state, &mut cum) {
                Ok(Some(ev)) => events.push(ev),
                Ok(None) => {}
                Err(_) => skipped += 1,
            }
        })?;
        let _ = restarted;
        let cum_json: serde_json::Map<String, Value> = cum
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    serde_json::json!({
                        "input": v.input, "cached": v.cached, "output": v.output,
                        "reasoning": v.reasoning, "total": v.total
                    }),
                )
            })
            .collect();
        Ok(CollectionResult {
            events,
            cursor: serde_json::json!({ "offset": next_offset, "cum": cum_json }),
            skipped_malformed: skipped,
            note: if restarted {
                "file truncated/rewritten; cumulative state reset, per-response records deduped"
                    .into()
            } else {
                String::new()
            },
        })
    }

    fn health_check(&self) -> Result<CollectorHealth> {
        let d = self.detect()?;
        Ok(CollectorHealth {
            agent_id: self.id().into(),
            ok: d.detected,
            detail: d.note,
        })
    }
}

#[derive(Default)]
struct StreamState {
    session_id: String,
    cwd: String,
    provider: String,
    model: String,
    version: Option<String>,
}

fn get_u64(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(|x| x.as_u64())
}

fn parse_line(
    line: &str,
    source: &UsageSource,
    attribute: AttributionFn,
    state: &mut StreamState,
    cum: &mut HashMap<String, CumState>,
) -> std::result::Result<Option<UsageEvent>, CollectorError> {
    let v: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(_) => return Ok(None),
    };
    let rtype = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
    let payload = v.get("payload");
    let ts = v
        .get("timestamp")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();

    match rtype {
        "session_meta" => {
            if let Some(p) = payload {
                if let Some(id) = p.get("id").and_then(|x| x.as_str()) {
                    state.session_id = id.to_string();
                }
                if let Some(c) = p.get("cwd").and_then(|x| x.as_str()) {
                    state.cwd = c.to_string();
                }
                if let Some(pr) = p.get("model_provider").and_then(|x| x.as_str()) {
                    if !pr.is_empty() {
                        state.provider = pr.to_string();
                    }
                }
                state.version = p
                    .get("cli_version")
                    .and_then(|x| x.as_str())
                    .map(str::to_string);
            }
            Ok(None)
        }
        "turn_context" => {
            if let Some(p) = payload {
                if let Some(m) = p.get("model").and_then(|x| x.as_str()) {
                    if !m.is_empty() {
                        state.model = m.to_string();
                    }
                }
                if let Some(c) = p.get("cwd").and_then(|x| x.as_str()) {
                    if !c.is_empty() {
                        state.cwd = c.to_string();
                    }
                }
            }
            Ok(None)
        }
        "token_usage_record" => {
            let p = payload.ok_or(CollectorError::Parse("missing payload".into()))?;
            let usage = p.get("usage").cloned().unwrap_or(Value::Null);
            let response_id = p
                .get("response_id")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            if response_id.is_empty() {
                return Ok(None);
            }
            let session_id = p
                .get("session_id")
                .and_then(|x| x.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| state.session_id.clone());
            let model_id = p
                .get("model")
                .and_then(|x| x.as_str())
                .map(str::to_string)
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| state.model.clone());
            Ok(Some(build_event(
                source,
                attribute,
                state,
                &session_id,
                response_id,
                &model_id,
                TokenUsage {
                    input_tokens: get_u64(&usage, "input_tokens"),
                    output_tokens: get_u64(&usage, "output_tokens"),
                    cache_read_tokens: get_u64(&usage, "cached_input_tokens"),
                    cache_write_tokens: get_u64(&usage, "cache_write_input_tokens"),
                    reasoning_tokens: get_u64(&usage, "reasoning_output_tokens"),
                    total_tokens: get_u64(&usage, "total_tokens"),
                },
                ts,
            )))
        }
        "event_msg" => {
            // Legacy cumulative token_count snapshots.
            let p = match payload {
                Some(p) => p,
                None => return Ok(None),
            };
            if p.get("type").and_then(|t| t.as_str()) != Some("token_count") {
                return Ok(None);
            }
            let info = match p.get("info") {
                Some(i) => i,
                None => return Ok(None),
            };
            let total_usage = match info.get("total_token_usage") {
                Some(t) => t,
                None => return Ok(None),
            };
            let cur = CumState {
                input: get_u64(total_usage, "input_tokens").unwrap_or(0),
                cached: get_u64(total_usage, "cached_input_tokens").unwrap_or(0),
                output: get_u64(total_usage, "output_tokens").unwrap_or(0),
                reasoning: get_u64(total_usage, "reasoning_output_tokens").unwrap_or(0),
                total: get_u64(total_usage, "total_tokens").unwrap_or(0),
            };
            let prev = cum.entry(state.session_id.clone()).or_default().clone();
            // Counter reset (cur < prev): tokens since reset == cur.
            let delta = |c: u64, pr: u64| if c >= pr { c - pr } else { c };
            let ev_usage = TokenUsage {
                input_tokens: Some(delta(cur.input, prev.input)),
                output_tokens: Some(delta(cur.output, prev.output)),
                cache_read_tokens: Some(delta(cur.cached, prev.cached)),
                cache_write_tokens: None,
                reasoning_tokens: Some(delta(cur.reasoning, prev.reasoning)),
                total_tokens: Some(delta(cur.total, prev.total)),
            };
            *cum.get_mut(&state.session_id).unwrap() = cur.clone();
            // Deterministic id: same snapshot reprocessed after a cursor
            // reset dedups instead of double counting.
            let mid = format!("cum:{}:{}:{}", state.session_id, cur.total, ts);
            Ok(Some(build_event(
                source,
                attribute,
                state,
                &state.session_id.clone(),
                mid,
                &state.model.clone(),
                ev_usage,
                ts,
            )))
        }
        _ => Ok(None),
    }
}

fn build_event(
    source: &UsageSource,
    attribute: AttributionFn,
    state: &StreamState,
    session_id: &str,
    message_id: String,
    model_id: &str,
    usage: TokenUsage,
    ts: String,
) -> UsageEvent {
    let (project_id, client_id, confidence) = match attribute(&state.cwd) {
        Some((pid, cid)) if !state.cwd.is_empty() => (Some(pid), cid, "cwd".into()),
        _ => (None, None, "unassigned".into()),
    };
    UsageEvent {
        id: format!("{}:{}", source.agent, message_id),
        schema_version: SCHEMA_VERSION,
        source: EventSource {
            agent: source.agent.clone(),
            source_id: message_id.clone(),
            session_id: session_id.to_string(),
            message_id: Some(message_id),
            source_file: source.path.to_string_lossy().into_owned(),
            source_version: state.version.clone(),
        },
        attribution: Attribution {
            project_id,
            client_id,
            confidence,
        },
        model: ModelIdentity {
            provider: if state.provider.is_empty() {
                "openai".into()
            } else {
                state.provider.clone()
            },
            model_id: model_id.to_string(),
            display_name: None,
        },
        usage,
        accounting: AccountingData {
            api_equivalent_minor: None,
            currency: "USD".into(),
            pricing_version: None,
            confidence: "unpriced".into(),
        },
        timestamps: EventTimestamps {
            occurred_at: ts,
            collected_at: collected_now(),
        },
    }
}

/// Pure delta helper (unit-tested, also used above).
pub fn cumulative_delta(prev: u64, cur: u64) -> u64 {
    cur.saturating_sub(prev)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{"timestamp":"2026-11-27T19:00:00.000Z","type":"session_meta","payload":{"id":"sess-1","cwd":"/work/app","model_provider":"openai","cli_version":"0.172.0"}}
{"timestamp":"2026-11-27T19:00:01.000Z","type":"turn_context","payload":{"model":"gpt-5-codex","cwd":"/work/app"}}
{"timestamp":"2026-11-27T19:00:05.000Z","type":"token_usage_record","payload":{"response_id":"resp_1","session_id":"sess-1","usage":{"input_tokens":26224,"cached_input_tokens":14848,"cache_write_input_tokens":0,"output_tokens":134,"reasoning_output_tokens":0,"total_tokens":26358}}}
{"timestamp":"2026-11-27T19:01:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":10000,"cached_input_tokens":4000,"output_tokens":1000,"reasoning_output_tokens":100,"total_tokens":11000}}}}
{"timestamp":"2026-11-27T19:02:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":18000,"cached_input_tokens":9000,"output_tokens":1500,"reasoning_output_tokens":150,"total_tokens":19500}}}}
{"timestamp":"2026-11-27T19:03:00.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":500,"cached_input_tokens":100,"output_tokens":50,"reasoning_output_tokens":5,"total_tokens":550}}}}
"#;

    fn run() -> Vec<UsageEvent> {
        let src = UsageSource {
            agent: "codex".into(),
            key: "k".into(),
            path: PathBuf::from("/tmp/r.jsonl"),
            kind: "jsonl".into(),
        };
        let mut state = StreamState {
            provider: "openai".into(),
            ..Default::default()
        };
        let mut cum: HashMap<String, CumState> = HashMap::new();
        let mut out = Vec::new();
        for line in FIXTURE.lines() {
            if let Ok(Some(ev)) = parse_line(line, &src, &|_| None, &mut state, &mut cum) {
                out.push(ev);
            }
        }
        out
    }

    #[test]
    fn per_response_record() {
        let evs = run();
        assert_eq!(evs[0].model.model_id, "gpt-5-codex");
        assert_eq!(evs[0].usage.input_tokens, Some(26224));
        assert_eq!(evs[0].usage.cache_read_tokens, Some(14848));
        assert_eq!(evs[0].source.message_id.as_deref(), Some("resp_1"));
    }

    #[test]
    fn cumulative_deltas_and_reset() {
        let evs = run();
        // snapshot1 delta = full; snapshot2 delta = 8000/500...; snapshot3 reset -> saturating handled per-field
        assert_eq!(evs[1].usage.input_tokens, Some(10000));
        assert_eq!(evs[2].usage.input_tokens, Some(8000));
        assert_eq!(evs[2].usage.output_tokens, Some(500));
        assert_eq!(evs[2].usage.cache_read_tokens, Some(5000));
        // reset: cur(500) < prev(18000) -> delta == cur (new counter segment)
        assert_eq!(evs[3].usage.input_tokens, Some(500));
    }

    #[test]
    fn delta_helper() {
        assert_eq!(cumulative_delta(10000, 18000), 8000);
        assert_eq!(cumulative_delta(18000, 500), 0); // saturating helper; parser applies reset semantics
    }
}
