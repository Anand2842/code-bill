# Database

SQLite (WAL, foreign keys on, busy timeout 5s), schema in
`crates/db/src/schema.sql`, applied idempotently; `PRAGMA user_version`
tracks migrations.

## Tables

`clients`, `projects`, `providers`, `agents`, `models`,
`pricing_versions`, `usage_events`, `collector_sources`,
`collector_cursors`, `sessions`, `subscriptions`, `subscription_payments`,
`subscription_allocations`, `invoice_subscription_charges`, `billing_rules`, `invoices`, `invoice_items`,
`invoice_payments`, `invoice_adjustments`, `audit_events`,
`project_exports`, `sync_jobs`, `meta`.

## Key invariants

- `usage_events.UNIQUE(agent_id, source_event_id)` — structural dedup.
  Re-insertion **upserts** token/cost fields only while the event is
  uninvoiced (OpenCode finalizes rows in place); invoiced events are
  never mutated (`InsertOutcome::Duplicate`), keeping finalized invoices
  reproducible.
- Token columns are nullable: `NULL` = not reported by source (never 0-faked).
- `api_equivalent_usd_exact` is the event cost in millionths of a cent, used
  for all totals; `api_equivalent_usd_minor` is the same rounded to cents.
  Priced at insert time with the catalogue version recorded in `pricing_version_id`.
  Historical events are **never repriced** by catalogue updates.
- `invoiced_invoice_id` marks billed events; only set at finalization.
- Finalized invoices are immutable (enforced in the DB layer + CLI).
- Indexes on (project, occurred_at), (client, occurred_at), (model,
  occurred_at), session, and unpaid events.

## Upgrading a v1 ledger

Opening a v1 ledger upgrades it to v2 in place. Uninvoiced events get exact
costs from their stored tokens, but only if today's price reproduces the
stored cents; otherwise the stored amount is kept. Invoiced events and
invoices are left as they are.

## Money

Integer minor units for amounts, exact integers for event costs. Prices are minor units per 1M tokens.
FX conversion uses rational rates (num/den), round-half-up.

## Backup / restore

`devmeter backup` uses `VACUUM INTO` to `~/.devmeter/data/backups/`.
`devmeter restore --from <file>` replaces the DB (WAL sidecars removed)
and runs `PRAGMA integrity_check`.
