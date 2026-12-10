# Contributing

## Rules

1. **Accounting correctness first.** Money is integer minor units; no
   floats for final values; missing data stays NULL — never fabricate.
2. Every pricing/allocation/billing change needs tests. Every collector
   needs a sanitized real-format fixture.
3. No LLM SDKs, no AI APIs, no telemetry, no prompt persistence. Ever.
4. Prefer small functions, typed errors, existing patterns. Surgical diffs.
5. `cargo fmt --all --check` and `cargo test --workspace` must pass.

## Adding a collector

Implement `UsageCollector` in `crates/collectors/src/lib.rs` style,
register in `all_collectors()`, add fixtures + parser tests, document in
COLLECTORS.md. Do not claim support without testing against real
source-format fixtures or a real installation.

## Pricing changes

Update `pricing-catalogue/catalogue.json` (+ per-provider splits +
`crates/core/src/catalogue.rs` bundled copy), bump catalogue version,
re-sign the manifest (RELEASE.md), and note the source/date. Mark
`verified` only when checked against the provider's public pricing page.
