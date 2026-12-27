# Testing

```bash
cargo test --workspace
cargo fmt --all --check
```

## Coverage by crate

- **core**: money formatting/rounding/FX; Anthropic cache pricing;
  OpenAI cached-split; incomplete/free outcomes; catalogue resolution
  (exact/family/unpriced/free); allocation reconciliation (largest
  remainder); hybrid billing (markup/tax/min/discount).
- **db**: dedup + summary, longest-prefix attribution, invoice
  immutability, cursor roundtrip.
- **collectors**: Claude parsing (multi-model, sidechain), Codex
  per-response + cumulative deltas + reset, generic ingest validation,
  OpenCode message parsing + read-only fixture DB roundtrip.
- **cli**: config roundtrip, catalogue pricing integration, FX conversion;
  exact cost of small events; v1 ledger upgrade; subscriptions charged once
  across invoices; covered usage not charged twice; client costs sum to what
  was paid; stale drafts refused.

## Fixtures

`fixtures/claude/sample.jsonl`, `fixtures/codex/sample.jsonl`,
`fixtures/opencode/make-fixture.sql` — sanitized, real-format samples
(exercised end-to-end: Claude 2 events multi-model, Codex 2 per-response +
2 cumulative deltas, OpenCode assistant priced + user skipped + free $0).

## Verified manually against real installations (2026-12-10, macOS arm64)

- Claude Code transcripts (real file): 6 events priced via opus family,
  in-file duplicates deduped.
- Codex CLI 0.172 rollout (real file): 26 per-response events; unknown
  model `gpt-6.2-astra` correctly unpriced.
- OpenCode real DB (read-only): 5,536 assistant messages collected
  (free-tier $0, others priced/unpriced honestly).
- Full flow: register → collect → subscription allocate (reconciles) →
  invoice preview/generate/finalize (immutable, PDF+CSV) → export →
  backup/restore → dashboard API → npm bootstrap (offline file://).
