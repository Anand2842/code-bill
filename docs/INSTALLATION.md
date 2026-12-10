# Installation

## One command (npm bootstrap)

```bash
npx devmeter init
```

The npm package is a small installer: it detects OS/arch, downloads the
matching release binary, verifies SHA-256 against `SHA256SUMS`, installs
to `~/.devmeter/bin`, and execs the binary with your arguments. A
pre-installed `devmeter` on PATH also works standalone — the binary has no
Node dependency.

Supported release targets: macOS arm64/x86_64, Linux x86_64/arm64,
Windows x86_64. Unsupported platforms fail with a clear message.

Offline/testing override: `DEVMETER_BINARY_URL=file:///path/to/release-dir`.

## Direct binary

Download from GitHub Releases, verify with `SHA256SUMS`, place on PATH,
then:

```bash
devmeter init
```

## From source

Requires Rust (edition 2024 toolchain):

```bash
cargo build --release
cargo test --workspace
```

## First run

`devmeter init` (or `npx devmeter init`) inside a repository:

1. Creates `~/.devmeter/` layout + `config.toml` if missing.
2. Opens/creates the global SQLite ledger.
3. Detects installed agents and prints detection results.
4. Registers the current repository (git root if present, else cwd),
   writes `.devmeter/config.toml`, adds gitignore entries.
5. Runs an initial historical collection.

`devmeter setup` additionally installs the background service
(macOS LaunchAgent, Linux systemd user unit, Windows scheduled task)
running `devmeter watch` under your user account — no root/admin needed.

## Environment variables

| Variable | Effect |
|---|---|
| `DEVMETER_HOME` | Global dir override (default `~/.devmeter`) |
| `CLAUDE_CONFIG_DIR` | Claude Code config dir (collector) |
| `CODEX_HOME` | Codex home dir (collector) |
| `DEVMETER_OPENCODE_DB` | Explicit OpenCode DB path (collector/tests) |
| `DEVMETER_PRICING_URL` | Pricing manifest URL override |
| `RUST_LOG` | Log filter (tracing) |

## Uninstall

```bash
devmeter uninstall            # removes background service only
devmeter uninstall --purge --yes   # also deletes ~/.devmeter
```
