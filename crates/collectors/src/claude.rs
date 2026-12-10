//! Claude Code collector.
//!
//! Source format (verified against real transcripts): JSONL files under
//! `~/.claude/projects/<encoded-cwd>/*.jsonl` (or `$CLAUDE_CONFIG_DIR`).
//! Assistant records carry `message{model,id,usage{input_tokens,
//! output_tokens, cache_creation_input_tokens, cache_read_input_tokens,
//! output_tokens_details.thinking_tokens}}`, plus top-level `sessionId`,
//! `cwd`, `timestamp`, `isSidechain`, `version`.
//!
//! Subagent (sidechain) turns are separate assistant messages with their
//! own usage and are NOT included in the parent message's usage, so each
//! assistant message is counted exactly once (deduped by message id in
//! the ledger). Counters such as `iterations` are ignored in favour of
//! the top-level `usage` aggregate to avoid double counting.

use crate::*;
use devmeter_core::{
    AccountingData, Attribution, EventSource, EventTimestamps, ModelIdentity, SCHEMA_VERSION,
    TokenUsage, UsageEvent,
};
use serde_json::Value;
use std::path::PathBuf;

pub struct ClaudeCollector;

impl ClaudeCollector {
    pub fn new() -> Self {
        Self
    }

    pub fn projects_dir(&self) -> PathBuf {
        if let Ok(d) = std::env::var("CLAUDE_CONFIG_DIR") {
            if !d.is_empty() {
                return PathBuf::from(d).join("projects");
            }
        }
        home_dir().join(".claude").join("projects")
    }
}

impl UsageCollector for ClaudeCollector {
    fn id(&self) -> &'static str {
        "claude-code"
    }
    fn display_name(&self) -> &'static str {
        "Claude Code"
    }

    fn detect(&self) -> Result<DetectionResult> {
        let dir = self.projects_dir();
        let sources = self.discover_sources()?;
        let mut version: Option<String> = None;
        if let Some(first) = sources.first() {
            if let Ok((lines, _, _)) = read_complete_lines(&first.path, 0) {
                for line in lines.iter().take(50) {
                    if let Ok(v) = serde_json::from_str::<Value>(line) {
                        if let Some(ver) = v.get("version").and_then(|x| x.as_str()) {
                            version = Some(ver.to_string());
                            break;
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
                format!("{} transcript files", sources.len())
            } else {
                format!("directory {} not found", dir.display())
            },
        })
    }

    fn discover_sources(&self) -> Result<Vec<UsageSource>> {
        let dir = self.projects_dir();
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
        let (lines, next_offset, restarted) = read_complete_lines(&source.path, offset)?;
        let mut events = Vec::new();
        let mut skipped = 0usize;
        for line in &lines {
            match parse_line(line, source, attribute) {
                Ok(Some(ev)) => events.push(ev),
                Ok(None) => {}
                Err(_) => skipped += 1,
            }
        }
        Ok(CollectionResult {
            events,
            cursor: serde_json::json!({ "offset": next_offset }),
            skipped_malformed: skipped,
            note: if restarted {
                "file truncated/rotated; re-read from start (dedup applies)".into()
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

fn parse_line(
    line: &str,
    source: &UsageSource,
    attribute: AttributionFn,
) -> std::result::Result<Option<UsageEvent>, CollectorError> {
    let v: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(_) => return Ok(None),
    };
    if v.get("type").and_then(|t| t.as_str()) != Some("assistant") {
        return Ok(None);
    }
    let msg = match v.get("message") {
        Some(m) => m,
        None => return Ok(None),
    };
    let usage = match msg.get("usage") {
        Some(u) => u,
        None => return Ok(None),
    };
    let model_id = msg
        .get("model")
        .and_then(|m| m.as_str())
        .unwrap_or("unknown")
        .to_string();
    let message_id = msg.get("id").and_then(|m| m.as_str()).map(str::to_string);
    let session_id = v
        .get("sessionId")
        .and_then(|s| s.as_str())
        .unwrap_or("unknown")
        .to_string();
    let occurred_at = v
        .get("timestamp")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    let cwd = v.get("cwd").and_then(|c| c.as_str()).unwrap_or("");
    let (project_id, client_id, confidence) = attribute_cwd(cwd, attribute);
    let reasoning = usage
        .get("output_tokens_details")
        .and_then(|d| d.get("thinking_tokens"))
        .and_then(|n| n.as_u64());
    let get = |k: &str| usage.get(k).and_then(|n| n.as_u64());
    let source_id = message_id
        .clone()
        .unwrap_or_else(|| format!("{}:{}", session_id, occurred_at));
    Ok(Some(UsageEvent {
        id: format!("{}:{}", source.agent, source_id),
        schema_version: SCHEMA_VERSION,
        source: EventSource {
            agent: source.agent.clone(),
            source_id: source_id.clone(),
            session_id,
            message_id,
            source_file: source.path.to_string_lossy().into_owned(),
            source_version: v
                .get("version")
                .and_then(|x| x.as_str())
                .map(str::to_string),
        },
        attribution: Attribution {
            project_id,
            client_id,
            confidence,
        },
        model: ModelIdentity {
            provider: provider_for_model(&model_id),
            model_id,
            display_name: None,
        },
        usage: TokenUsage {
            input_tokens: get("input_tokens"),
            output_tokens: get("output_tokens"),
            cache_read_tokens: get("cache_read_input_tokens"),
            cache_write_tokens: get("cache_creation_input_tokens"),
            reasoning_tokens: reasoning,
            total_tokens: None,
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

fn attribute_cwd(cwd: &str, attribute: AttributionFn) -> (Option<String>, Option<String>, String) {
    if cwd.is_empty() {
        return (None, None, "unassigned".into());
    }
    match attribute(cwd) {
        Some((pid, cid)) => (Some(pid), cid, "cwd".into()),
        None => (None, None, "unassigned".into()),
    }
}

pub fn provider_for_model(model_id: &str) -> String {
    let m = model_id.to_ascii_lowercase();
    if m.starts_with("claude") {
        "anthropic".into()
    } else if m.starts_with("gpt")
        || m.starts_with("o1")
        || m.starts_with("o3")
        || m.starts_with("o4")
        || m.starts_with("codex")
    {
        "openai".into()
    } else if m.starts_with("gemini") {
        "google".into()
    } else if m.starts_with("grok") {
        "xai".into()
    } else {
        "unknown".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{"type":"user","message":{"role":"user","content":"hi"},"sessionId":"s1","cwd":"/work/app","timestamp":"2026-12-01T10:00:00.000Z","uuid":"u1"}
{"type":"assistant","message":{"id":"msg_aaa","type":"message","role":"assistant","model":"claude-sonnet-4-5-20250929","usage":{"input_tokens":100,"cache_creation_input_tokens":2000,"cache_read_input_tokens":500,"output_tokens":300,"output_tokens_details":{"thinking_tokens":42}}},"sessionId":"s1","cwd":"/work/app","timestamp":"2026-12-01T10:00:05.000Z","isSidechain":false,"version":"2.0.1","uuid":"u2"}
{"type":"assistant","message":{"id":"msg_bbb","type":"message","role":"assistant","model":"claude-haiku-4-5","usage":{"input_tokens":10,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":20}},"sessionId":"s1","cwd":"/work/app","timestamp":"2026-12-01T10:00:09.000Z","isSidechain":true,"version":"2.0.1","uuid":"u3"}
"#;

    #[test]
    fn parses_assistant_usage() {
        let src = UsageSource {
            agent: "claude-code".into(),
            key: "k".into(),
            path: PathBuf::from("/tmp/t.jsonl"),
            kind: "jsonl".into(),
        };
        let mut out = Vec::new();
        for line in FIXTURE.lines() {
            if let Ok(Some(ev)) = parse_line(line, &src, &|_| None) {
                out.push(ev);
            }
        }
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].model.model_id, "claude-sonnet-4-5-20250929");
        assert_eq!(out[0].model.provider, "anthropic");
        assert_eq!(out[0].usage.cache_write_tokens, Some(2000));
        assert_eq!(out[0].usage.cache_read_tokens, Some(500));
        assert_eq!(out[0].usage.reasoning_tokens, Some(42));
        assert_eq!(out[1].model.model_id, "claude-haiku-4-5");
    }
}
