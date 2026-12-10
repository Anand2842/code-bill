# Release

## Maintainer signing key

The catalogue manifest is signed with Ed25519. The public key is embedded
in the binary (`PRICING_PUBKEY_HEX` in `apps/cli/src/main.rs`); the
private key must live **offline**, never in git.

Generate/rotate (maintainer machine only):

```bash
cargo run -p devmeter --example sign -- \
  pricing-catalogue/catalogue.json pricing-catalogue/manifest.json
# prints PUBLIC_KEY_HEX + PRIVATE_KEY_HEX once (new key) — store the
# private key in a password manager / hardware token, embed the public
# key in a release commit. Re-sign future catalogues with:
# cargo run -p devmeter --example sign -- pricing-catalogue/catalogue.json pricing-catalogue/manifest.json <PRIVATE_KEY_HEX>
```

Status: the signing key was rotated to a fresh maintainer key before the
first public push (2026-12-11); its private half is held offline by the
maintainer and must never enter git.

## Build & publish a release

Tag `vX.Y.Z` on GitHub. `.github/workflows/release.yml` builds the five
targets (macOS arm64/x86_64, Linux x86_64/arm64, Windows x86_64), names
assets `devmeter-<target>[.exe]`, writes `SHA256SUMS`, and attaches them
to the GitHub Release. The npm bootstrap (`npm/`) downloads from the
matching release tag — publish with `npm publish` in `npm/` after the
tag exists (version in `npm/package.json` must match the tag).

Manual local build:

```bash
cargo build --release --locked
./target/release/devmeter --version
```

## Verify before tagging

```bash
cargo fmt --all --check
cargo test --workspace
devmeter pricing verify   # after a pricing update
```
