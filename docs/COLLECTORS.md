# Collectors

Shared interface (`crates/collectors/src/lib.rs`): `detect`,
`discover_sources`, `collect(source, cursor, attribute)`, `health_check`.
Cursors are opaque JSON persisted per source in `collector_cursors`.
File sources are streamed line-by-line (bounded memory regardless of
transcript size — measured ~10 MB peak even on 300 MB rollouts).

All formats below were verified against real installations on the
development machine; sanitized fixtures live in `fixtures/`.

## Claude Code (`claude-code`)

- Data dir: `$CLAUDE_CONFIG_DIR/projects` or `~/.claude/projects`, recursive `*.jsonl`.
- Records: `type:"assistant"`, `message{model,id,usage{...}}`, top-level
  `sessionId`, `cwd`, `timestamp`, `isSidechain`, `version`.
- Usage mapping: `input_tokens`, `output_tokens`,
  `cache_read_input_tokens` → cache_read,
  `cache_creation_input_tokens` → cache_write,
  `output_tokens_details.thinking_tokens` → reasoning.
- The top-level `usage` aggregate is used (never the nested `iterations`
  array). Sidechain (subagent) messages are separate assistant messages
  with their own usage and are counted once each; ledger-level dedup by
  `(agent, message_id)` prevents any double counting.
- Incremental: byte offset per file; trailing partial line deferred;
  truncation/rotation restarts at 0 (dedup makes this safe).

## Codex CLI (`codex`)

- Data dir: `$CODEX_HOME/sessions` or `~/.codex/sessions`, recursive `*.jsonl`.
- `session_meta` → session id/cwd/provider/cli_version;
  `turn_context` → current model/cwd.
- **Preferred**: `token_usage_record` → per-response `usage`
  (`input_tokens`, `cached_input_tokens`, `cache_write_input_tokens`,
  `output_tokens`, `reasoning_output_tokens`, `total_tokens`),
  deduped by `response_id`.
- **Legacy cumulative**: `event_msg`/`token_count` snapshots are converted
  to deltas (`cur - prev` per field, reset-aware: if `cur < prev` the
  counter restarted and delta = `cur`). Cumulative state persists in the
  cursor; synthetic ids make reprocessing idempotent.
- OpenAI convention: cached tokens are *inside* `input_tokens`; pricing
  splits fresh vs cached (see PRICING.md).

## OpenCode (`opencode`)

- DB discovery: `$DEVMETER_OPENCODE_DB`, `$XDG_DATA_HOME/opencode/opencode.db`,
  `~/.local/share/opencode/opencode.db`, `~/.config/opencode/opencode.db`.
- Opened **read-only** (`SQLITE_OPEN_READ_ONLY`). Schema validated
  (`session`/`message` tables + required columns) before any read;
  unsupported schema disables the collector with a diagnostic.
- Per-message granularity from `message.data` JSON: `role`, `providerID`,
  `modelID`, `tokens{input,output,reasoning,cache{read,write},total}`,
  `path.cwd` (fallback `session.directory`). User messages skipped.
- Cursor: `(time_created, id)` watermark with a **10-minute overlap
  window**: OpenCode creates assistant rows with zero tokens and
  finalizes them in place seconds later. The overlap re-read plus ledger
  upsert (uninvoiced rows only) picks up those finalizations instead of
  freezing zeros — verified live against this machine's DB (streaming
  0/0 row corrected to real counts on the next collect). 20k rows per
  run — repeat `collect` or run `watch` for very large databases.

## Generic JSONL ingestion

`devmeter ingest --format jsonl --stdin|--file PATH [--project NAME]`
validates canonical `UsageEvent` lines (schema version, non-empty
agent/model/timestamp) and runs them through the same pricing/dedup
pipeline. Third-party collectors need only emit this format.

## Adding a collector

Implement `UsageCollector`, register it in `all_collectors()`, add a
sanitized fixture under `fixtures/<agent>/`, and add parser tests.
Never store prompt/source fields — extract usage and discard the rest.
