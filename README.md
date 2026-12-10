# DevMeter

**One installation. Every supported coding agent. One unified usage ledger. Transparent client billing.**

DevMeter is an open-source, local-first AI coding usage tracker and client
billing system. It reads the local transcripts and databases that coding
agents (Claude Code, Codex CLI, OpenCode) already write on your machine,
normalizes every event into one ledger, prices it against a maintained
catalogue of published API rates, records what you actually paid for
subscriptions, allocates those costs across client projects, and generates
transparent invoices.

**DevMeter never spends AI credits to calculate AI costs.** There is no LLM
SDK anywhere in the dependency tree, no AI API calls, no telemetry, and no
cloud dependency for core functionality. All accounting is deterministic
integer arithmetic in a native Rust binary.

## Why

If you bill clients for work done with AI coding agents, you face questions
no tool answers today:

- How many tokens were used on *this* client project?
- Which model and which agent was responsible?
- What would that usage have cost at published API rates?
- What did I actually pay for subscriptions, and how do I split that fairly?
- Which usage has already been invoiced?

DevMeter answers all of them from your own machine's records.

## Quick start

```bash
npx devmeter init        # one command: install binary, init runtime, register this repo
devmeter status          # what's detected, what was collected
devmeter usage --month   # tokens + API-equivalent cost
devmeter dashboard       # http://127.0.0.1:4317
```

Or install the binary directly (`devmeter init`), or build from source:

```bash
cargo build --release
```

### Typical billing flow

```bash
cd ~/work/client-project
devmeter init --client "Acme Ltd"          # register once (idempotent)
devmeter subscription add --provider anthropic --plan "Claude Max" \
  --amount 200.00 --currency USD --payment-date 2026-12-01 \
  --period-start 2026-12-01 --period-end 2026-12-31
devmeter subscription allocate              # usage-weighted, reconciles exactly
devmeter invoice preview --project client-project --from 2026-12-01 --to 2026-12-31
devmeter invoice generate --project client-project --from 2026-12-01 --to 2026-12-31   # DRAFT + PDF
devmeter invoice finalize INV-2026-0001     # immutable after this
devmeter export --project client-project    # .devmeter/usage.jsonl + summary.json + CSV
```

## How it works

```
Claude Code (JSONL) ─┐
Codex CLI   (JSONL) ─┼─► collectors ─► normalize ─► dedupe ─► attribute ─► price ─► SQLite ledger
OpenCode    (SQLite)─┘                                                              │
                                                            preview / invoice / PDF / CSV / dashboard
```

- **Collectors** parse each agent's real on-disk format (verified against
  actual installations — see `docs/COLLECTORS.md`), incrementally, with
  per-source cursors. Prompt content is discarded immediately; only usage
  numbers are kept.
- **Normalization** maps every source to one canonical event schema
  (`docs/DATABASE.md`). Missing values stay `NULL` — never fabricated zeros.
- **Deduplication** is structural: `(agent, source event id)` is unique, so
  re-scans, file rewrites and repeated exports can never double-count.
- **Attribution** longest-prefix matches event working directories against
  registered project roots (git worktrees included). Ambiguous usage stays
  unassigned — it is never silently billed.
- **Pricing** is integer minor-unit math against a signed, checksummed
  catalogue (`docs/PRICING.md`). Unknown models are `unpriced`, dated
  snapshots resolve by family and are marked as such.
- **Billing** is hybrid: API-equivalent + subscription allocation, then
  markup, fixed fees, discounts, caps/floors and tax (`docs/BILLING.md`).
  Finalized invoices are immutable; corrections use new invoices/adjustments.

## Commands

| Command | Purpose |
|---|---|
| `init` / `setup` | Initialize runtime, register repo; `setup` also installs the background service |
| `status` / `doctor` / `discover` | Health, diagnostics, agent detection |
| `collect` / `watch` / `reconcile` | Incremental collection, continuous watching, full re-scan |
| `usage` / `breakdown` | Totals by period/project/client; grouped breakdowns |
| `projects` / `clients` | Registry management |
| `pricing status/check/update/history/verify` | Signed catalogue management |
| `subscription add/list/allocate` | Record payments and allocate across projects |
| `invoice preview/generate/finalize/list/show` | Client billing |
| `export` | Project JSONL + summary + CSV (idempotent) |
| `ingest --format jsonl --stdin/--file` | Generic event ingestion for other agents |
| `dashboard` | Local web UI on 127.0.0.1 (default port 4317) |
| `backup` / `restore` | Ledger backup and restore |
| `uninstall` | Remove service; `--purge --yes` deletes global data |

## Supported coding agents

| Agent | Source | Status |
|---|---|---|
| Claude Code | `~/.claude/projects/**/*.jsonl` (`CLAUDE_CONFIG_DIR`) | Tested against real transcripts |
| Codex CLI | `~/.codex/sessions/**/*.jsonl` (`CODEX_HOME`), per-response records + cumulative-delta fallback | Tested against real rollouts (CLI 0.172) |
| OpenCode | SQLite `opencode.db` (read-only) | Tested against a real database |

New agents can be added as collectors implementing one trait, or via the
generic JSONL ingest command — billing never changes.

## Privacy & security

- Local-first: everything stays on your machine; dashboard binds to
  `127.0.0.1` only.
- Prompt/source content is **never** persisted — collectors extract usage
  fields and discard the rest immediately.
- OpenCode's database is opened read-only.
- Pricing updates are SHA-256 + Ed25519 verified; invalid updates are rejected.
- Project usage exports are added to `.gitignore` by default.
- Full rules: `docs/SECURITY.md`.

## Architecture

Rust workspace (edition 2024): `crates/core` (canonical model, pricing,
allocation, billing math), `crates/db` (SQLite ledger), `crates/collectors`
(Claude/Codex/OpenCode/generic), `apps/cli` (binary, dashboard, watcher,
PDF/CSV). See `docs/ARCHITECTURE.md`.

## Documentation

- `docs/PRD.md` — product requirements (source specification)
- `docs/ARCHITECTURE.md`, `docs/INSTALLATION.md`, `docs/COLLECTORS.md`
- `docs/DATABASE.md`, `docs/PRICING.md`, `docs/BILLING.md`
- `docs/SECURITY.md`, `docs/CONTRIBUTING.md`, `docs/TESTING.md`, `docs/RELEASE.md`
- `IMPLEMENTATION_STATUS.md` — what is implemented, tested, and remaining

## Limitations (honest list)

- Model prices are maintainer-curated published API prices; `verified`
  flags indicate maintainer checks. Unknown models stay unpriced.
- Exchange rates are indicative mid-rates, overridable in config — invoices
  snapshot the rate used.
- OpenCode collection reads in batches (20k messages/run); run `collect`
  again or use `watch` for very large databases.
- Multi-currency subscription allocation converts via USD at invoice time.
- Hosted/sync dashboard is V2 and does not exist in V1.

## License

MIT. See `LICENSE`.

## Contributing

See `docs/CONTRIBUTING.md`. Accounting correctness beats convenience:
every pricing/allocation/billing change needs tests.
