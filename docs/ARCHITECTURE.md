# Architecture

## Principles

Local-first, deterministic, offline-capable. The accounting core is pure
integer arithmetic; collectors are thin format adapters.

## Workspace

```
devmeter/
├── Cargo.toml                  # workspace (edition 2024)
├── apps/cli/                   # `devmeter` binary: CLI, watcher, dashboard, PDF
│   ├── src/main.rs             # clap surface + command implementations
│   ├── src/config.rs           # ~/.devmeter/config.toml
│   ├── src/collect.rs          # collect → attribute → price → insert pipeline
│   ├── src/invoice.rs          # invoice math/PDF/CSV rendering
│   ├── src/dashboard.rs        # Axum server + JSON API
│   ├── src/service.rs          # LaunchAgent / systemd / schtasks install
│   └── examples/sign.rs        # maintainer catalogue-signing tool (dev only)
├── crates/core/                # canonical model, money, pricing, allocation, billing
├── crates/db/                  # SQLite ledger (rusqlite, bundled) + schema.sql
├── crates/collectors/          # UsageCollector trait + claude/codex/opencode/generic
├── dashboard/index.html        # static UI (embedded in binary)
├── fixtures/                   # real-format sanitized samples
├── pricing-catalogue/          # catalogue.json + signed manifest.json
├── npm/                        # bootstrap installer package
└── .github/workflows/          # CI + release builds
```

## Data flow

1. **Detect/discover** per collector (`UsageCollector` trait).
2. **Collect** incrementally: byte-offset cursors for JSONL files,
   `(time_created,id)` watermark for OpenCode.
3. **Normalize** to `UsageEvent` (core types). Pricing fields are filled at
   the ingestion boundary so historical prices never silently change.
4. **Attribute** via longest-prefix cwd → registered project snapshot.
5. **Price** with the loaded catalogue (bundled, downloaded-verified, local
   overrides), exact integers (millionths of a cent), rounded only in totals.
6. **Insert** with `INSERT OR IGNORE` on `UNIQUE(agent_id, source_event_id)`.
7. **Outputs**: CLI tables, dashboard JSON API, invoices (PDF/CSV),
   project exports (JSONL/summary with SHA-256 checksum).

## Storage

- Global (authoritative): `~/.devmeter/` — `config/`, `data/devmeter.db`,
  `pricing/`, `logs/`, `invoices/`, `runtime/`, `exports/`, `bin/`.
  Override with `DEVMETER_HOME` (used by tests).
- Project (derived): `<repo>/.devmeter/` — `config.toml`, `usage.jsonl`,
  `summary.json`, `exports/`. Usage files are gitignored by default.

## Threading/background

`watch` runs a poll loop plus a Notify-based file watcher on detected data
dirs (debounced). Collection is single-threaded and transactional per
source cursor; the dashboard locks the ledger mutex per request.

## Deliberate deviations from the PRD sketch

| PRD | Implementation | Reason |
|---|---|---|
| SQLx async DB access | rusqlite (bundled SQLite, sync) | Compile-time/runtime query complexity avoided; sync transactions are simpler and correct for a local embedded DB. Schema/tables follow PRD §7. |
| async collector trait | sync `UsageCollector` trait | All sources are local files/SQLite; sync keeps cursor+insert transactional. Method names/shapes preserved. |
| Ratatui TUI (optional) | not in V1 | CLI + dashboard cover the surface; spec marks TUI optional. |
