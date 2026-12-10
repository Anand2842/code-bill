# DevMeter

[![CI](https://github.com/Anand2842/code-bill/actions/workflows/ci.yml/badge.svg)](https://github.com/Anand2842/code-bill/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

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

## Table of contents

- [Why](#why)
- [Download & install](#download--install)
- [Quick start (2 minutes)](#quick-start-2-minutes)
- [The billing workflow](#the-billing-workflow)
- [How it works](#how-it-works)
- [Commands](#commands)
- [Supported coding agents](#supported-coding-agents)
- [Pricing: verified, signed, overridable](#pricing-verified-signed-overridable)
- [Dashboard](#dashboard)
- [Privacy & security](#privacy--security)
- [Troubleshooting](#troubleshooting)
- [Architecture](#architecture)
- [Development](#development)
- [Limitations](#limitations)
- [Documentation & contributing](#documentation--contributing)

## Why

If you bill clients for work done with AI coding agents, you face questions
no tool answers today:

- How many tokens were used on *this* client project?
- Which model and which agent was responsible?
- What would that usage have cost at published API rates?
- What did I actually pay for subscriptions, and how do I split that fairly?
- Which usage has already been invoiced?

DevMeter answers all of them from your own machine's records.

## Download & install

### Option A — one command (npm bootstrap)

```bash
npx devmeter init
```

The npm package is a tiny installer: it detects your OS/architecture,
downloads the matching release binary, verifies its SHA-256 checksum
against the release `SHA256SUMS`, installs it to `~/.devmeter/bin`, and
runs the command you asked for. Everything after that is the native
binary — Node is never involved in accounting.

### Option B — direct binary download

From [GitHub Releases](https://github.com/Anand2842/code-bill/releases),
download the asset for your platform and verify it:

| Platform | Asset |
|---|---|
| macOS (Apple silicon) | `devmeter-aarch64-apple-darwin` |
| macOS (Intel) | `devmeter-x86_64-apple-darwin` |
| Linux (x86_64) | `devmeter-x86_64-unknown-linux-gnu` |
| Linux (ARM64) | `devmeter-aarch64-unknown-linux-gnu` |
| Windows (x86_64) | `devmeter-x86_64-pc-windows-msvc.exe` |

```bash
sha256sum -c SHA256SUMS   # verify, then put the binary on your PATH
devmeter init
```

### Option C — build from source

Requires a Rust toolchain supporting edition 2024:

```bash
git clone https://github.com/Anand2842/code-bill.git
cd code-bill
cargo build --release
./target/release/devmeter init
```

No runtime requirements afterwards: no Node, no database server, no
internet needed for core accounting.

## Quick start (2 minutes)

```bash
# 1. In any client repository, initialize DevMeter (idempotent):
devmeter init --client "Acme Ltd"

# 2. It detects your agents and imports historical usage:
#    claude-code  detected=yes  ...  +N events
#    codex        detected=yes  ...  +N events
#    opencode     detected=yes  ...  +N events

# 3. Check what you've used:
devmeter status
devmeter usage --today
devmeter usage --month --project my-app

# 4. Look at the dashboard:
devmeter dashboard        # http://127.0.0.1:4317

# 5. Keep it running in the background (optional):
devmeter setup            # installs a LaunchAgent / systemd user service / scheduled task
```

From then on, just use your coding agents normally. DevMeter collects
new usage incrementally (watcher + poll), attributes it to the right
project by working directory, and prices it — no prompts are ever stored.

## The billing workflow

```bash
# Record what you really paid (never inferred from tokens):
devmeter subscription add --provider anthropic --plan "Claude Max" \
  --amount 200.00 --currency USD --payment-date 2026-12-01 \
  --period-start 2026-12-01 --period-end 2026-12-31

# Split it across projects, usage-weighted (reconciles to the cent):
devmeter subscription allocate

# Preview a client invoice (writes nothing):
devmeter invoice preview --project client-a --from 2026-12-01 --to 2026-12-31

# Generate a DRAFT invoice + PDF + CSV evidence:
devmeter invoice generate --project client-a --from 2026-12-01 --to 2026-12-31

# Finalize (immutable from here; its events are marked billed):
devmeter invoice finalize INV-2026-0001

# Export the project's full ledger next to the code (gitignored by default):
devmeter export --project client-a     # .devmeter/usage.jsonl, summary.json, exports/usage.csv
```

Invoice math is transparent and reproducible:

```
base     = API-equivalent cost + subscription allocation
total    = base + markup (default 20%) ± adjustments − discounts, then tax
```

Every invoice stores a JSON snapshot (token totals, by-agent/by-model
breakdowns, FX rate, catalogue version) so any figure can be re-derived.

## How it works

```
Claude Code (JSONL) ─┐
Codex CLI   (JSONL) ─┼─► collectors ─► normalize ─► dedupe ─► attribute ─► price ─► SQLite ledger
OpenCode    (SQLite)─┘                                                              │
                                                            preview / invoice / PDF / CSV / dashboard
```

- **Collectors** parse each agent's real on-disk format, incrementally,
  with persistent cursors. Prompt content is discarded immediately; only
  usage numbers are kept. OpenCode's database is opened read-only;
  OpenCode finalizes message rows in place, so the collector re-reads a
  small overlap window and upserts (invoiced rows are never mutated).
- **Normalization** maps every source to one canonical event schema
  (`docs/DATABASE.md`). Missing values stay `NULL` — never fabricated zeros.
- **Deduplication** is structural: `(agent, source event id)` is unique,
  so re-scans, file rotations and repeated exports can never double-count.
- **Attribution** longest-prefix matches event working directories
  against registered project roots (git worktrees included). Ambiguous
  usage stays unassigned — it is never silently billed. Fix it with
  `devmeter assign --agent … --event … --project …`.
- **Pricing** is integer minor-unit math against a signed, checksummed
  catalogue (`docs/PRICING.md`). Unknown models are `unpriced`, dated
  model snapshots resolve by family and are marked as such.
- **Billing** is hybrid: API-equivalent + allocated subscriptions, then
  markup, fixed fees, discounts, caps/floors and tax (`docs/BILLING.md`).
  Finalized invoices are immutable; corrections use new
  invoices/adjustments.

Storage: the global ledger at `~/.devmeter/data/devmeter.db` is
authoritative; each project's `.devmeter/` folder holds derived,
gitignored exports.

## Commands

| Command | Purpose |
|---|---|
| `init` | Initialize runtime (if needed) and register the current repository; imports history |
| `setup` | `init` + install the background service (`devmeter watch`) |
| `status` | Runtime, collectors, pricing, projects, unpriced/unassigned counts |
| `doctor` | Database integrity, collector health, paths, pricing signature, service |
| `discover` | Detect installed agents, versions and data sources |
| `collect [--agent …]` | One incremental collection pass |
| `watch [--interval N]` | Continuous collection (file watcher + poll) |
| `reconcile --all` | Full re-scan; reports inserted/duplicates/malformed |
| `usage [--today\|--month\|--from/--to] [--project/--client]` | Token and cost totals |
| `breakdown --by agent\|model\|project\|provider` | Grouped usage |
| `projects list\|add` | Project registry |
| `clients list\|add` | Client registry |
| `pricing status\|check\|update\|history\|verify` | Signed catalogue management |
| `subscription add\|list\|allocate` | Record payments; allocate across projects |
| `invoice preview\|generate\|finalize\|list\|show` | Client billing |
| `export [--project …]` | Project JSONL + summary + CSV (idempotent, checksummed) |
| `ingest --format jsonl --stdin\|--file` | Generic event ingestion for other agents |
| `assign` | Manually attribute one event to a project |
| `dashboard [--port N]` | Local web UI (default `http://127.0.0.1:4317`) |
| `backup` / `restore` | Ledger backup and restore |
| `uninstall [--purge --yes]` | Remove service; optionally delete global data |

Run `devmeter <command> --help` for flags.

## Supported coding agents

| Agent | Source format | Notes |
|---|---|---|
| Claude Code | `~/.claude/projects/**/*.jsonl` (`CLAUDE_CONFIG_DIR`) | Assistant-message usage incl. cache tiers; subagent turns counted once |
| Codex CLI | `~/.codex/sessions/**/*.jsonl` (`CODEX_HOME`) | Per-response records preferred; legacy cumulative counters converted to deltas |
| OpenCode | SQLite `opencode.db`, opened read-only | Per-message provider/model/tokens; schema-validated, safe-disable on drift |
| Anything else | `devmeter ingest --format jsonl` | Emit canonical events; same pricing/dedup pipeline |

All three collectors were tested against real installations and history
on the development machine (see `docs/TESTING.md`).

## Pricing: verified, signed, overridable

Catalogue 1.1.0 (46 models) was verified on 2026-12-10 against official
provider pricing pages — Anthropic, OpenAI, Google, xAI, DeepSeek (full
source list in `docs/PRICING.md`). Highlights:

- Version-aware Anthropic tiers (Opus 4.5+ $5/$25, Opus 5.5 $4/$20 with
  its special cache-read rate, Sonnet 5.x $2/$10, Haiku 5.5 $0.10/$0.50).
- New OpenAI models incl. `gpt-6.2-astra` ($8/$40) seen in real rollouts.
- Retired xAI `grok-3/4` ids resolve to current grok-4.3 routed rates.
- Free OpenCode endpoints (`*-free`, Big Pickle) price at genuine $0.

Updates ship as a small signed manifest (SHA-256 + Ed25519, verified
against the key embedded in the binary) from
`raw.githubusercontent.com/Anand2842/code-bill/main/pricing-catalogue/`.
Invalid updates are rejected; offline use falls back to the bundled
catalogue. Override anything locally: per-model prices and FX rates are
configurable in `~/.devmeter/config.toml` (`model_overrides`,
`fx_overrides`). Historical events are never silently repriced.

## Dashboard

`devmeter dashboard` serves a dependency-free local UI at
`http://127.0.0.1:4317`: totals (input/output/cache tokens), API-equivalent
and unbilled amounts, usage by agent and by model, projects, the recent
usage ledger, subscriptions and invoices — always from the real ledger,
works fully offline, no build step.

## Privacy & security

- Local-first: everything stays on your machine; dashboard binds to
  `127.0.0.1` only. No telemetry, no uploads, ever.
- Prompt/source content is **never** persisted — collectors extract usage
  fields and discard the rest immediately.
- OpenCode's database is opened read-only.
- Pricing updates are SHA-256 + Ed25519 verified; invalid ones rejected.
- Project usage exports are added to `.gitignore` on `init`.
- Finalized invoices are immutable; accounting history is never rewritten.
- Full rules: `docs/SECURITY.md`.

## Troubleshooting

- **`unpriced` counts in `status`** — the model isn't in the catalogue
  (new/unknown model). It stays unpriced by design; add a local override
  in `config.toml` or wait for a catalogue update (`devmeter pricing update`).
- **`unassigned` counts** — events whose working directory matched no
  registered project. Register more paths (`devmeter projects add`) for
  future events; fix individual past events with `devmeter assign`.
- **OpenCode seems behind** — collection reads in batches; run
  `devmeter collect` again or `devmeter watch`. Streaming messages
  finalize seconds later and are picked up via the overlap window.
- **Pricing check warnings** — harmless: DevMeter continues offline with
  the last verified (or bundled) catalogue.
- **Moved repository** — attribution is by path; re-register the new
  location (`devmeter projects add`) — old events keep their history.

Environment overrides: `DEVMETER_HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`,
`DEVMETER_OPENCODE_DB`, `DEVMETER_PRICING_URL`, `RUST_LOG`.

## Architecture

Rust workspace (edition 2024): `crates/core` (canonical model, pricing,
allocation, billing math), `crates/db` (SQLite ledger), `crates/collectors`
(Claude/Codex/OpenCode/generic), `apps/cli` (binary, dashboard, watcher,
PDF/CSV). See `docs/ARCHITECTURE.md` for details and deliberate deviations
from the original PRD sketch (e.g. rusqlite instead of SQLx — same schema,
simpler embedded operation).

## Development

```bash
cargo test --workspace        # 37 tests: pricing, allocation, collectors, ledger, billing
cargo fmt --all --check
cargo build --release
```

Accounting correctness beats convenience: every pricing/allocation/billing
change needs tests; every collector needs a sanitized real-format fixture.
See `docs/CONTRIBUTING.md`.

## Limitations

- Prices are published list prices (standard tier, USD). Tiered/long-context
  and time-of-day (DeepSeek peak) pricing variants are approximated with
  base-tier rates and documented in `docs/PRICING.md`.
- FX rates are indicative mid-rates (overridable); invoices snapshot the
  rate used.
- Multi-currency allocation converts via USD at invoice time.
- Hosted/sync dashboard and team accounts are a possible V2; V1 is
  single-user, local-only by design.

## Documentation & contributing

- `docs/PRD.md` — product requirements (source specification)
- `docs/ARCHITECTURE.md`, `docs/INSTALLATION.md`, `docs/COLLECTORS.md`
- `docs/DATABASE.md`, `docs/PRICING.md`, `docs/BILLING.md`
- `docs/SECURITY.md`, `docs/CONTRIBUTING.md`, `docs/TESTING.md`, `docs/RELEASE.md`
- `IMPLEMENTATION_STATUS.md` — what is implemented, tested, and remaining

Contributions welcome — see `docs/CONTRIBUTING.md`.

## License

MIT. See `LICENSE`.
