# DevMeter V1 — Implementation Status

Last updated: 2026-12-11 · Version 1.0.0 · Platform tested: macOS arm64

## Implemented

### P0 — accounting core
- Canonical `UsageEvent` schema (PRD §6) with NULL-for-missing semantics.
- SQLite ledger: all PRD §7 tables, WAL, FKs, unique dedup index,
  integer minor-unit money, pricing-version rows, audit events.
- Pricing engine: per-category integer math, Anthropic cache-separate and
  OpenAI cached-included conventions, reasoning never double-billed,
  exact/family/unpriced/free/incomplete outcomes.
- Subscription allocation: usage-weighted + equal, largest-remainder
  exact reconciliation (verified: USD 200.00 → USD 200.00).
- Hybrid billing: API-equivalent + allocation → markup → fees/discounts/
  clamps → tax; invoice lifecycle DRAFT→FINALIZED with immutability
  enforced in the DB layer; PDF + CSV evidence generation.

### P0 — collectors (all tested against real installations)
- **Claude Code**: JSONL transcripts, byte-offset cursors, partial-line
  handling, rotation recovery, sidechain handling, model+usage extraction.
  Real-file proof: 6 events, opus-family priced $4.35, duplicates skipped.
- **Codex CLI** (tested on 0.172 rollouts): per-response
  `token_usage_record` preferred; legacy cumulative `token_count`
  converted to reset-aware deltas with persisted state. Real-file proof:
  26 events; unknown future model honestly unpriced.
- **OpenCode**: read-only SQLite, schema validation with safe disable,
  per-message parsing, watermark cursor. Real-DB proof: 5,536 assistant
  messages collected (free-tier models genuinely $0).
- **Generic JSONL ingest** with schema validation.

### P1
- Background runtime: `watch` (Notify watcher + poll), service install
  (LaunchAgent/systemd/schtasks), recovery via persisted cursors.
- Dashboard: Axum on 127.0.0.1:4317, static UI + JSON API over real data
  (overview/projects/ledger/subscriptions/invoices), no build step.
- Project attribution: longest-prefix cwd matching (worktrees supported),
  manual assign command, unassigned queue visibility.
- One-command install: npm bootstrap (platform detect → download →
  SHA-256 verify → `~/.devmeter/bin` → exec), tested offline via file://.
- Signed pricing catalogue: SHA-256 + Ed25519 manifest verified in code;
  tamper rejection tested. Daily best-effort check, offline-safe.

### Commands (all functional)
init, setup, status, doctor, discover, collect, watch, usage, breakdown,
projects list/add, clients list/add, pricing status/check/update/history/
verify, subscription add/list/allocate, invoice preview/generate/finalize/
list/show, export, reconcile, dashboard, ingest, assign, backup, restore,
uninstall.

## Tests

- `cargo test --workspace`: **40 passed** (core 22, collectors 9, db 6, cli 3).
- `cargo fmt --all --check`: clean. Zero build warnings.
- Release binary builds (11 MB) for the host target; CI covers 5 targets.
- End-to-end on real machine data (isolated `DEVMETER_HOME`):
  register → collect (5,563 events, 3 agents) → re-collect (0 inserted,
  dedup proof) → allocate (reconciles) → invoice generate/finalize
  (PDF+CSV, immutable re-finalize rejected, events marked) → export →
  backup/restore (integrity ok) → dashboard API → pricing verify/tamper.

## Deviations from PRD sketch (documented in ARCHITECTURE.md)

- rusqlite sync instead of SQLx async; sync collector trait instead of
  async-trait. Schemas, tables and semantics follow the PRD.
- Ratatui TUI omitted (PRD marks it optional).
- OpenCode reads in 20k-row batches per collect run.
- Fixed post-release: `init --client` now links an already-registered
  project; collectors stream files line-by-line (bounded memory — a
  305 MB transcript previously spiked ~900 MB and could be jetsam-killed
  on small machines; now ~10 MB peak).

## Known limitations

- Prices are maintainer-curated published API prices (`verified` flags);
  unknown models stay unpriced by design. FX rates are indicative and
  overridable; invoices snapshot the rate used.
- The default pricing manifest URL points at the (not yet published)
  public repo; until then updates fail soft to the bundled catalogue.
  The production signing key was rotated in before first public push
  (RELEASE.md); keep the private half offline.
- Multi-currency allocation converts via USD at invoice time.
- npm package is ready (`npm/`) but not yet published to the registry.

## Remaining work (post-V1)

- P2: hosted dashboard/sync, team accounts, additional agent collectors.
- Publish npm package (GitHub repo published; signing key rotated pre-push).
- Per-client/project billing-rule CLI management (rules exist in DB;
  one-off overrides available on invoice commands).
