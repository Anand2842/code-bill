# Pricing

## Two different numbers (never conflated)

1. **API-equivalent cost** — what the same tokens would cost at published
   provider API rates. Computed per event at ingestion.
2. **Actual subscription expenditure** — what you recorded paying
   (`subscription add`). Never inferred from tokens.

## Formula (exact integers, only totals are rounded)

```
cost = Σ_category tokens_category × price_category_per_million   (millionths of a cent)
```

Costs are stored exactly per event and rounded half up only when a total is
shown or invoiced. DevMeter 1.0.x rounded every category of every event to
whole cents, which could turn thousands of small events into $0.00.

Provider conventions handled explicitly:

- **Anthropic**: `input_tokens` excludes cache; cache read/write billed at
  their own rates (cache write = 5-minute TTL rate).
- **OpenAI / Codex / xAI**: cached tokens are *inside* `input_tokens`;
  billed fresh at input rate, cached at cached-input rate.
- **Reasoning tokens** are already inside output totals — never re-billed.

## Catalogue 1.1.0 — verified 2026-12-10

46 models. Prices are USD cents per 1M tokens from official provider
pricing pages, checked 2026-12-10:

| Provider | Source (official) |
|---|---|
| Anthropic | https://platform.claude.com/docs/en/about-claude/pricing |
| OpenAI | https://developers.openai.com/api/docs/pricing |
| Google | https://ai.google.dev/gemini-api/docs/pricing |
| xAI | https://docs.grok.com/developers/pricing (SpaceXSI docs, updated 2026-12-08) |
| DeepSeek | https://api-docs.deepseek.com/quick_start/pricing |
| OpenCode (free endpoints) | Observed `cost=0` on 5,456 `*-free` + 120 `big-pickle` messages in a real OpenCode DB |

`verified=true` = read from the provider's own page on the date above.
`verified=false` = historical launch-era price for retired models not on
current pages (kept so old transcripts price consistently).

Notable corrections in 1.1.0 vs 1.0.0:

- Anthropic tiers are version-aware: Opus 4.5+ $5/$25, Opus 5.5 $4/$20
  (cache read 0.05× = $0.20), Sonnet 5.x $2/$10, Haiku 5.5 $0.10/$0.50.
  Legacy Opus 4.0/4.1 remain $15/$75.
- OpenAI: added `gpt-6.2-astra` $8/$40 (seen in real Codex rollouts),
  `gpt-5.1/5.2/5.3-codex`, `gpt-5.4-mini/nano`. Removed unverifiable
  `codex-mini-latest`.
- xAI: `grok-3`/`grok-4` retired 2026-05-15 and now route to grok-4.3
  ($1.25/$2.50) — family rules price those ids at successor rates.
- DeepSeek: current `deepseek-flash` / `deepseek-v4-pro` at **off-peak**
  rates (peak hours = 2×; DevMeter has no time-of-day tiering — see
  Limitations). Cache-hit prices below $0.005/M are rounded to whole cents
  per 1M tokens (0–2¢).
- Gemini 2.5 Pro uses the ≤200k-token tier ($1.25/$10); >200k tier is
  $2.50/$15 and currently not modelled. Gemini 3.8 Flash uses the promo
  price through 2026-12-31 ($0.75/$3.75), not the Jan-2027 $1.50/$7.50.
  Gemini 3.x non-flash tiers price as `unpriced` (no verified rate).
- OpenCode `big-pickle` is genuinely $0 (observed), as are all `*-free`
  endpoints (suffix rule, empirically `cost=0` in source data).

Model resolution: exact id → `-free` suffix ($0) → version-aware family
rules (confidence `family`) → `unpriced` (NULL cost, never guessed).
Local overrides in `~/.devmeter/config.toml` (`model_overrides`) win
for contractual rates.

## Signed updates

`pricing-catalogue/manifest.json` carries catalogue version, SHA-256 of
`catalogue.json`, and an Ed25519 signature over the digest, verified
against the public key embedded in the binary. `devmeter pricing update`
verifies both before persisting; failures keep the last valid catalogue.
A daily check runs opportunistically during `collect`/`watch`; failures
never block collection. Manifest URL:
`https://raw.githubusercontent.com/Anand2842/code-bill/main/pricing-catalogue/manifest.json`
(override: `DEVMETER_PRICING_URL` or `pricing_url` config). Keys:
see `docs/RELEASE.md`.

## FX

Rational mid-rates verified 2026-12-10: USD→INR 92.76 (2319/25),
USD→EUR 0.93 (93/100), USD→GBP 0.775 (31/40). Indicative only —
overridable via `fx_overrides` in config; invoices snapshot the rate used.
