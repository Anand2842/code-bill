-- DevMeter ledger schema v2 (PRD section 7, extended).
CREATE TABLE IF NOT EXISTS clients (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    email TEXT,
    billing_currency TEXT NOT NULL DEFAULT 'INR',
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS projects (
    id TEXT PRIMARY KEY,
    client_id TEXT REFERENCES clients(id),
    name TEXT NOT NULL,
    root_path TEXT NOT NULL UNIQUE,
    status TEXT NOT NULL DEFAULT 'active',
    currency TEXT NOT NULL DEFAULT 'INR',
    is_internal INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS providers (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS agents (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS models (
    id TEXT PRIMARY KEY,
    provider_id TEXT NOT NULL REFERENCES providers(id),
    model_name TEXT NOT NULL,
    model_family TEXT
);

CREATE TABLE IF NOT EXISTS pricing_versions (
    id TEXT PRIMARY KEY,
    model_id TEXT NOT NULL REFERENCES models(id),
    input_per_million_minor INTEGER,
    output_per_million_minor INTEGER,
    cache_read_per_million_minor INTEGER,
    cache_write_per_million_minor INTEGER,
    currency TEXT NOT NULL DEFAULT 'USD',
    effective_from TEXT NOT NULL,
    effective_to TEXT,
    catalogue_version TEXT NOT NULL,
    verified INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS usage_events (
    id TEXT PRIMARY KEY,
    source_event_id TEXT NOT NULL,
    project_id TEXT REFERENCES projects(id),
    client_id TEXT REFERENCES clients(id),
    agent_id TEXT NOT NULL REFERENCES agents(id),
    model_id TEXT REFERENCES models(id),
    session_id TEXT,
    message_id TEXT,
    source_file TEXT,
    input_tokens INTEGER,
    output_tokens INTEGER,
    cache_read_tokens INTEGER,
    cache_write_tokens INTEGER,
    reasoning_tokens INTEGER,
    actual_cost_minor INTEGER,
    api_equivalent_usd_minor INTEGER,
    api_equivalent_usd_exact INTEGER, -- millionths of a cent; NULL = pre-v2 row
    currency TEXT NOT NULL DEFAULT 'USD',
    pricing_version_id TEXT REFERENCES pricing_versions(id),
    confidence TEXT NOT NULL,
    invoiced_invoice_id TEXT,
    occurred_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE(agent_id, source_event_id)
);
CREATE INDEX IF NOT EXISTS idx_usage_project_date ON usage_events(project_id, occurred_at);
CREATE INDEX IF NOT EXISTS idx_usage_client_date ON usage_events(client_id, occurred_at);
CREATE INDEX IF NOT EXISTS idx_usage_model_date ON usage_events(model_id, occurred_at);
CREATE INDEX IF NOT EXISTS idx_usage_session ON usage_events(session_id);
CREATE INDEX IF NOT EXISTS idx_usage_unbilled ON usage_events(invoiced_invoice_id, occurred_at);

CREATE TABLE IF NOT EXISTS collector_sources (
    id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL REFERENCES agents(id),
    source_key TEXT NOT NULL UNIQUE,
    path TEXT NOT NULL,
    last_seen_at TEXT
);

CREATE TABLE IF NOT EXISTS collector_cursors (
    source_key TEXT PRIMARY KEY,
    cursor_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    agent_id TEXT REFERENCES agents(id),
    project_id TEXT REFERENCES projects(id),
    started_at TEXT,
    last_seen_at TEXT
);

CREATE TABLE IF NOT EXISTS subscriptions (
    id TEXT PRIMARY KEY,
    provider TEXT NOT NULL,
    plan_name TEXT NOT NULL,
    amount_minor INTEGER NOT NULL,
    currency TEXT NOT NULL DEFAULT 'USD',
    interval_label TEXT NOT NULL DEFAULT 'monthly',
    payment_date TEXT NOT NULL,
    period_start TEXT NOT NULL,
    period_end TEXT NOT NULL,
    tax_minor INTEGER NOT NULL DEFAULT 0,
    renewal_date TEXT,
    allocation_method TEXT NOT NULL DEFAULT 'usage_weighted',
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS subscription_payments (
    id TEXT PRIMARY KEY,
    subscription_id TEXT REFERENCES subscriptions(id),
    amount_minor INTEGER NOT NULL,
    currency TEXT NOT NULL,
    payment_date TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS subscription_allocations (
    id TEXT PRIMARY KEY,
    subscription_id TEXT NOT NULL REFERENCES subscriptions(id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES projects(id),
    amount_minor INTEGER NOT NULL,
    method TEXT NOT NULL DEFAULT 'usage_weighted',
    computed_at TEXT NOT NULL,
    UNIQUE(subscription_id, project_id)
);

CREATE TABLE IF NOT EXISTS billing_rules (
    id TEXT PRIMARY KEY,
    scope_type TEXT NOT NULL,
    scope_id TEXT,
    markup_basis_points INTEGER NOT NULL DEFAULT 2000,
    tax_basis_points INTEGER NOT NULL DEFAULT 0,
    fixed_fee_minor INTEGER NOT NULL DEFAULT 0,
    minimum_charge_minor INTEGER,
    maximum_charge_minor INTEGER,
    discount_basis_points INTEGER NOT NULL DEFAULT 0,
    currency TEXT NOT NULL DEFAULT 'INR',
    created_at TEXT NOT NULL,
    UNIQUE(scope_type, scope_id)
);

CREATE TABLE IF NOT EXISTS invoices (
    id TEXT PRIMARY KEY,
    number TEXT NOT NULL UNIQUE,
    client_id TEXT REFERENCES clients(id),
    project_id TEXT REFERENCES projects(id),
    period_start TEXT NOT NULL,
    period_end TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'DRAFT',
    currency TEXT NOT NULL,
    api_equivalent_minor INTEGER NOT NULL DEFAULT 0,
    subscription_allocation_minor INTEGER NOT NULL DEFAULT 0,
    markup_minor INTEGER NOT NULL DEFAULT 0,
    tax_minor INTEGER NOT NULL DEFAULT 0,
    total_minor INTEGER NOT NULL DEFAULT 0,
    snapshot_json TEXT,
    created_at TEXT NOT NULL,
    finalized_at TEXT
);

-- What each invoice charged of each subscription (subscription currency).
CREATE TABLE IF NOT EXISTS invoice_subscription_charges (
    invoice_id TEXT NOT NULL REFERENCES invoices(id) ON DELETE CASCADE,
    subscription_id TEXT NOT NULL REFERENCES subscriptions(id),
    amount_minor INTEGER NOT NULL,
    allocation_minor INTEGER NOT NULL, -- the project's full share at that time
    PRIMARY KEY(invoice_id, subscription_id)
);

CREATE TABLE IF NOT EXISTS invoice_items (
    id TEXT PRIMARY KEY,
    invoice_id TEXT NOT NULL REFERENCES invoices(id) ON DELETE CASCADE,
    description TEXT NOT NULL,
    amount_minor INTEGER NOT NULL,
    kind TEXT NOT NULL DEFAULT 'usage'
);

CREATE TABLE IF NOT EXISTS invoice_payments (
    id TEXT PRIMARY KEY,
    invoice_id TEXT NOT NULL REFERENCES invoices(id),
    amount_minor INTEGER NOT NULL,
    currency TEXT NOT NULL,
    paid_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS invoice_adjustments (
    id TEXT PRIMARY KEY,
    invoice_id TEXT NOT NULL REFERENCES invoices(id),
    amount_minor INTEGER NOT NULL,
    reason TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS audit_events (
    id TEXT PRIMARY KEY,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    action TEXT NOT NULL,
    details_json TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS project_exports (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id),
    exported_at TEXT NOT NULL,
    path TEXT NOT NULL,
    event_count INTEGER NOT NULL,
    checksum TEXT
);

CREATE TABLE IF NOT EXISTS sync_jobs (
    id TEXT PRIMARY KEY,
    job_type TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    created_at TEXT NOT NULL,
    finished_at TEXT
);

CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT
);
