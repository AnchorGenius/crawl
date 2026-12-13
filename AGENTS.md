# Agent Rules for `crawl/`

- Keep `clients/*` strictly decoupled from core internals: UI clients may depend only on `crates/crawl-app-api` (never `crawl-engine`, `crawl-store`, `crawl-sync`, SQLite, or HTTP clients).
- Keep `clients/rune/` excluded from the root Cargo workspace so Rune's `[patch.crates-io]` overrides never leak into the core crates, CLI, or headless worker.
- Text for people: short plain sentences, no em dash.
- Never commit secrets, tokens, hostnames, tailnet addresses, or usernames.
- Never push or create a remote without explicit owner approval.
