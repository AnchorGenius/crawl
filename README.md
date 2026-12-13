# AnchorGenius Crawl

Open-source, local-first SEO crawler with a replaceable native UI client architecture.

## Workspace layout

- `crates/crawl-engine`: async HTTP/2 crawler, polite host pacer, `robots.txt` and sitemap XML discovery, manual redirect chain tracer, HTML/meta/link/schema extractor, gzipped raw HTML capture with SHA-256, and lazy Chrome/Chromium JS rendering (`PageRenderer`).
- `crates/crawl-store`: local SQLite WAL persistence, indexed virtual-table row queries, page inspector views, cloud overlay joins (`url_overlays`), CSV export, and run-to-run diffs.
- `crates/crawl-sync`: AnchorGenius Cloud ADR-0033 raw-page upload client, reverse-sync overlay client, and org crawl-slice worker protocol (`HttpSyncClient`).
- `crates/crawl-app-api`: UI-framework-agnostic client boundary (`AppHandle`, `Command`, `AppEvent`, `PageQuery`, `PageSlice`, `CloudSyncConfig`, Inkwake theme tokens).
- `crates/crawl-cli`: headless CLI (`ag-crawl run`, `runs`, `inspect`, `export`, `diff`, `sync`, `worker`).
- `clients/rune`: native GPU-rendered desktop client built on `anomalyco/rune` with virtualized 10k+ row scrolling, sortable columns, run diff view, CSV export, JS rendering toggle, and Cloud Connect modal. Isolated in its own Cargo workspace so Rune's `[patch.crates-io]` overrides stay out of the core workspace.

## Replaceable client rule

Every UI client under `clients/` depends only on `crates/crawl-app-api`. Clients never import `crawl-engine`, `crawl-store`, `crawl-sync`, SQLite, or HTTP libraries directly. Swapping Rune for GPUI (or adding another client) touches zero core code.

## Commands (inside `nix develop`)

```bash
# Core workspace + CLI
cargo test --workspace
cargo run -p crawl-cli -- run https://example.com --max-pages 50 --db ./crawl.db
cargo run -p crawl-cli -- run https://example.com --render-js --db ./crawl.db
cargo run -p crawl-cli -- sync --website 1 --api-url https://anchorgenius.com --token "$AG_TOKEN" --db ./crawl.db
cargo run -p crawl-cli -- worker --org my-org --node laptop-1 --api-url https://anchorgenius.com --token "$AG_TOKEN"

# Rune desktop client (isolated workspace)
cargo test --manifest-path clients/rune/Cargo.toml
cargo run --manifest-path clients/rune/Cargo.toml
cargo run --manifest-path clients/rune/Cargo.toml -- --scene seeded --snap ./preview.png
```
