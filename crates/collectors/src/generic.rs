//! Generic JSONL ingestion (`devmeter ingest --format jsonl`).
//! Accepts canonical `UsageEvent` JSON per line and validates the schema.
//! Third-party collectors can emit this format without touching billing.

use devmeter_core::UsageEvent;

#[derive(Debug, Clone)]
pub struct IngestOutcome {
    pub events: Vec<UsageEvent>,
    pub errors: Vec<String>,
}

pub fn parse_generic_jsonl(text: &str) -> IngestOutcome {
    let mut events = Vec::new();
    let mut errors = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match serde_json::from_str::<UsageEvent>(line) {
            Ok(ev) => match validate(&ev) {
                Ok(()) => events.push(ev),
                Err(e) => errors.push(format!("line {}: {e}", i + 1)),
            },
            Err(e) => errors.push(format!("line {}: invalid JSON: {e}", i + 1)),
        }
    }
    IngestOutcome { events, errors }
}

fn validate(ev: &UsageEvent) -> Result<(), String> {
    if ev.schema_version != devmeter_core::SCHEMA_VERSION {
        return Err(format!("unsupported schema_version {}", ev.schema_version));
    }
    if ev.source.agent.trim().is_empty() {
        return Err("missing source.agent".into());
    }
    if ev.source.source_id.trim().is_empty()
        && ev.source.message_id.as_deref().unwrap_or("").is_empty()
    {
        return Err("missing source id".into());
    }
    if ev.model.model_id.trim().is_empty() {
        return Err("missing model.model_id".into());
    }
    if ev.timestamps.occurred_at.trim().is_empty() {
        return Err("missing timestamps.occurred_at".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_canonical_rejects_garbage() {
        let good = r#"{"id":"x:1","schema_version":1,"source":{"agent":"myagent","source_id":"1","session_id":"s","message_id":null,"source_file":"-","source_version":null},"attribution":{"project_id":null,"client_id":null,"confidence":"unassigned"},"model":{"provider":"openai","model_id":"gpt-5","display_name":null},"usage":{"input_tokens":10,"output_tokens":5,"cache_read_tokens":null,"cache_write_tokens":null,"reasoning_tokens":null,"total_tokens":null},"accounting":{"api_equivalent_minor":null,"currency":"USD","pricing_version":null,"confidence":"unpriced"},"timestamps":{"occurred_at":"2026-12-01T00:00:00Z","collected_at":"2026-12-01T00:00:00Z"}}"#;
        let out = parse_generic_jsonl(&format!("{good}\nnot json\n"));
        assert_eq!(out.events.len(), 1);
        assert_eq!(out.errors.len(), 1);
    }
}
