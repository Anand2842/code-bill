# Pricing

## Two different numbers (never conflated)

1. **API-equivalent cost** — what the same tokens would cost at published
   provider API rates. Computed per event at ingestion.
2. **Actual subscription expenditure** — what you recorded paying
   (`subscription add`). Never inferred from tokens.

## Formula (integer math, per category, round-half-up)

```
cost = Σ_category round(tokens_category × price_category_per_million / 1e6)
```

Provider conventions handled explicitly:

- **Anthropic**: `input_tokens` excludes cache; cache read/write billed at
  their own rates.
- **OpenAI/Codex**: `cached_input_tokens` is *inside* `input_tokens`;
  billed fresh at input rate, cached at cached-input rate.
- **Reasoning tokens** are already inside output totals — never re-billed.

## Catalogue

`pricing-catalogue/catalogue.json` (split per provider under
`catalogue/`), versioned (`1.0.0`), prices in USD cents per 1M tokens,
`verified` flag = maintainer checked against the public pricing page.
The same data is compiled into the binary as the bundled fallback, so
core accounting works fully offline.

Model resolution order: exact id → `-free` suffix handling (OpenCode Zen
free endpoints are genuinely $0) → family inference (e.g.
`claude-sonnet-4-5-20250929` → sonnet tier, marked confidence `family`).
No match → `unpriced` with NULL cost. Local overrides in
`~/.devmeter/config.toml` (`model_overrides`) win for contractual rates.

## Signed updates

`pricing-catalogue/manifest.json` contains catalogue version, SHA-256 of
`catalogue.json`, and an Ed25519 signature over the digest. The public
key is embedded in the binary; the private key is held offline by the
maintainer (tool: `cargo run --example sign`, see RELEASE.md).

`devmeter pricing update` fetches the manifest + catalogue, verifies
checksum **and** signature, and only then persists. Failures keep the
last valid catalogue. A daily check runs opportunistically during
`collect`/`watch` when enabled in config; failures never block collection.

Current manifest URL: `https://raw.githubusercontent.com/Anand2842/code-bill/main/pricing-catalogue/manifest.json`
(override: `DEVMETER_PRICING_URL` or `pricing_url` in config). Until the
public repository is published, updates simply fail soft and the bundled
catalogue is used — this is expected and safe.

## FX

Rates are rational (num/den), e.g. USD→INR 167/2 (83.50). These are
indicative maintainer-curated mid-rates, overridable via
`fx_overrides` in config, and snapshotted into each invoice.
