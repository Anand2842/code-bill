# Security & Privacy

## Hard rules (enforced in code)

1. Prompt content and source code are **never persisted**. Collectors
   parse transcript records in memory, extract usage fields, discard the
   rest, and never write raw records to DB or logs.
2. No provider credentials are read or needed for collection.
3. Nothing is uploaded. No telemetry. Dashboard binds `127.0.0.1` only.
4. OpenCode's DB is opened with `SQLITE_OPEN_READ_ONLY`.
5. Pricing updates require valid SHA-256 + Ed25519 signature; failures
   keep the last verified catalogue.
6. Finalized invoices are immutable; accounting history is never silently
   rewritten or repriced.
7. Project exports (`.devmeter/usage.jsonl`, `summary.json`, `exports/`)
   are added to `.gitignore` on `init`.

## Local protections

- Global dir `~/.devmeter` is user-owned; DB in WAL mode with integrity
  checks (`doctor`, `restore`).
- The pricing signing private key is **not** in the repository (generated
  for this deliverable, stored outside the repo with 0600 perms). A
  production maintainer key must be generated offline and the public key
  rotated via a normal release (see RELEASE.md).

## Threat model notes

DevMeter trusts the local machine and the user's own agent data
directories. It does not defend against a malicious local process with
the same user rights — standard for local-first tools. Network use is
limited to explicit `pricing check/update` fetches (and the npm
bootstrap download, checksum-verified).
