# Pricing catalogue

- `catalogue.json` — full catalogue (USD cents per 1M tokens).
- `catalogue/<provider>.json` — per-provider splits.
- `manifest.json` — catalogue version, SHA-256, Ed25519 signature,
  publication timestamp, minimum compatible version.

Consumed by `devmeter pricing update` (verified before use) and mirrored
in compiled form in `crates/core/src/catalogue.rs` as the offline
fallback. Bump `catalogue_version`, update both copies, re-sign
(see `docs/RELEASE.md`).

`verified: true` = maintainer checked against the provider's public
pricing page. Unverified entries are best-effort published prices and
can be overridden any time in `~/.devmeter/config.toml`.
