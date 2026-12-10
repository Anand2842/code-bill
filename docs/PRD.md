# DevMeter PRD (source specification)

Version 2.0 — Approved for implementation. The full requirements document
as provided for this build (product vision, architecture decisions,
collector specs, data model, pricing/billing rules, CLI surface, testing
and acceptance criteria) is the controlling specification for this
repository. Key constraints honored throughout:

- Rust, local-first, zero AI consumption, offline-capable core.
- Three primary collectors (Claude Code, Codex, OpenCode) + generic ingest.
- SQLite global ledger authoritative; project JSONL derived exports.
- Integer minor-unit money; signed pricing catalogue; exact allocation
  reconciliation; immutable finalized invoices.
- No prompt/source persistence; no fake data anywhere.

See `IMPLEMENTATION_STATUS.md` for the requirement-by-requirement outcome
and honest list of deviations/limitations.
