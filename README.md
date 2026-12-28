# AnchorGenius Crawl

Open-source (MIT), local-first SEO crawler with a native GPU desktop app (`ag-crawl-rune`) and a headless Rust CLI (`ag-crawl`).

Run unlimited technical crawls from your own IP and hardware with no paywall URL cap, then optionally connect [AnchorGenius Cloud](https://anchorgenius.com/docs/crawl/cloud-sync) for 28-day Search Console overlays, cloud audits, Claude and ChatGPT access, and team crawl workers at zero fetch credits.

## Full documentation

Read the complete user documentation on [anchorgenius.com/docs/crawl](https://anchorgenius.com/docs/crawl):

- [Overview & local vs cloud comparison](https://anchorgenius.com/docs/crawl)
- [Install and build](https://anchorgenius.com/docs/crawl/install)
- [Desktop app guide (Sounding Desk)](https://anchorgenius.com/docs/crawl/desktop)
- [Command-line reference (`ag-crawl`)](https://anchorgenius.com/docs/crawl/cli)
- [Cloud sync and team workers](https://anchorgenius.com/docs/crawl/cloud-sync)

## What is included

### Core Rust workspace

- `crates/crawl-engine`: async HTTP/2 crawler, global request pacer honoring `Crawl-delay`, `robots.txt` and gzipped/namespaced XML sitemap discovery (deferred seeding to preserve click depth), manual redirect chain tracer (up to 10 hops), 11 page issue detectors, gzipped raw HTML snapshots with SHA-256, headless Chrome/Chromium JS rendering (`PageRenderer`), deterministic DOM content and section analysis (boilerplate stripping, signal ratio, 11 content lints, AI Passage Readiness, Flesch readability, term alignment, missing-alt image evidence, section diffs), structured data validation (JSON-LD, Microdata, RDFa, 14 Schema.org Rich Result families, 5 1:1 HTML parity checks, OpenGraph/Twitter Cards, `hreflang` and feed discovery), redirect-aware `HEAD`/`GET` link probing, crawl presets (`Conservative`, `Balanced`, `Fast`, `Unlimited`), and Live Weirs.
- `crates/crawl-store`: local SQLite WAL store (`crawl_runs`, `pages`, `links`, `url_overlays`, `link_probes`), Sounding Desk analytical engine (single-pass BFS depth strata, URL templates, root-cause folding, link corridors, What-If Bridge simulator, latency histogram), longitudinal single-URL page history with field/section/schema diffs, template content and schema blueprints, 3-tier link status resolution, run-to-run diffs, and formula-safe CSV export.
- `crates/crawl-export`: pure-Rust export and shareable report framework supporting formula-safe RFC 4180 CSV, aligned plain-text/Markdown tables, JSON, multi-sheet OOXML `.xlsx` workbooks, self-contained interactive HTML reports (interactive SVG charts, series toggles, counts-vs-% switching, cross-filtering, inline CSV/SVG downloads, light/dark toggle, strict CSP, and small AnchorGenius watermark), and isolated headless Chromium PDF reports.
- `crates/crawl-sync`: AnchorGenius Cloud raw HTML upload client (zero fetch credits), 28-day Search Console reverse-sync overlay client, and org crawl-slice worker protocol (`HttpSyncClient`).
- `crates/crawl-app-api`: UI-framework-agnostic client boundary (`AppHandle`, `Command`, `AppEvent`, `PageDigest`, `WorkspaceState`, `ActivityLog`, per-chart and full-report export builders, canonical `template_health_score`, Inkwake light/dark palettes, default XDG SQLite path).
- `crates/crawl-cli`: headless CLI binary `ag-crawl` (`run`, `runs`, `inspect`, `export`, `diff`, `sync`, `worker`).

### Native desktop client (`clients/rune`)

Isolated in its own Cargo workspace so Rune's `[patch.crates-io]` overrides never leak into core crates, CLI, or headless workers:

- **Crawls Hub & Speed Presets:** site silhouette cards with run deltas, Safe/Balanced/Fast/Unlimited presets, Live Weir mid-crawl exclusions, robots/sitemap/Chrome JS toggles.
- **Sounding Desk, 5 Drill-Down Hubs & 5 Optical Lenses:** Site Health gauge, clickable Site Summary cards opening dedicated Level-1 hubs (Architecture, Templates, Issues, Outliers, Signals & Links), Structure depth strata, Hydration raw-vs-JS curtain wipe, Flow Sankey river + live What-If Bridge depth simulator, plus Demand (GSC clicks) and Bridges (competing pages & semantic links) when connected to AnchorGenius Cloud.
- **Universal Exports, Per-Column Filters & Shareable Reports:** clickable column sorting, per-column cell-value filtering, numeric range filters, and inline `CSV | XLSX | TXT` export capsules across all 32 desktop tables/lists (every export honors active filters and writes a `Filters Applied` sheet/section), plus the Export Shareable Report modal generating offline interactive HTML, PDF, Excel `.xlsx`, plain-text, CSV, and JSON reports for full sites, templates, or individual pages.
- **Live Crawl Loading Stage & Progress Indicators:** dedicated staging view during active crawls with 4-stage pipeline stepper, live URL stream, elapsed/pace telemetry, origin wait notice, opt-in preliminary data peek, and a slim persistent progress banner.
- **Template Cutaway & Blueprints:** inbound link corridors, anomaly buckets, Template Content Blueprint (consensus H2/H3 skeleton + missing-section outliers), and Template Schema & Rich Coverage.
- **Six-tab Page Detail Inspector:** Digest & Audit (expandable Needs Attention drawers, missing-alt image evidence, 8 follow-up actions), Content Structure (Document Flow minimap, lints, highlighted heading tree), Schema & Rich Data (Rich Result cards, social preview, 1:1 HTML parity, Entity Graph, raw JSON-LD blocks, hreflang/feeds), Incoming Links, Outgoing Links (6 filters + live on-demand `HEAD` probing), and History (4 sparklines + field/section/schema diffs).
- **W1 Genius Display System:** subtle framed four-ink sea-glass (`#DDE9F2`) and moonlit (`#316284`) print plates with dynamic on-watch / off-watch poses and dry watch hints across welcome, Cloud Connect, Site Summary, Export modal, and empty states (toggleable in Settings).
- **Split View, Ledger & Chrome:** side-by-side page and run comparison with signed deltas, 10k+ row virtualized Scoped Ledger, native file pickers, Activity Log drawer, Inkwake Light and Midnight Ocean Dark themes, and `Alt+Left`/`Alt+Right` navigation.

## Replaceable client rule

Every UI client under `clients/` depends only on `crates/crawl-app-api`. Clients never import `crawl-engine`, `crawl-store`, `crawl-sync`, `crawl-export`, SQLite, or HTTP libraries directly.

## Quick start (inside `nix develop` or Cargo)

```bash
# Core workspace tests and CLI build
cargo test --workspace --locked
cargo build --release --workspace --locked

# Polite local crawl (default: 250 pages, depth 5, 2 workers, 1.5 req/s, ./crawl.db)
cargo run -p crawl-cli -- run https://example.com --max-pages 500 --concurrency 4 --rps 5 --db ./crawl.db
cargo run -p crawl-cli -- run https://example.com --render-js --db ./crawl.db

# Query, export charts/reports, and compare local runs
cargo run -p crawl-cli -- runs --db ./crawl.db
cargo run -p crawl-cli -- inspect --filter issues --limit 40 --db ./crawl.db
cargo run -p crawl-cli -- export --out ./crawl.csv --db ./crawl.db
cargo run -p crawl-cli -- export --format html --out ./site-report.html --db ./crawl.db
cargo run -p crawl-cli -- export --format pdf --out ./site-report.pdf --db ./crawl.db
cargo run -p crawl-cli -- export --template "/products/*" --format xlsx --out ./products.xlsx --db ./crawl.db
cargo run -p crawl-cli -- export --chart click-depth --format xlsx --out ./click-depth.xlsx --db ./crawl.db
cargo run -p crawl-cli -- export --chart outliers-broken --format csv --out ./broken.csv --db ./crawl.db
cargo run -p crawl-cli -- diff 1 2 --db ./crawl.db

# Sync to AnchorGenius Cloud (0 fetch credits; token needs archive:write and archive:read)
cargo run -p crawl-cli -- sync --website 1 --api-url https://anchorgenius.com --token "$AG_TOKEN" --db ./crawl.db

# Run a headless org crawl-slice worker (register node_key first via /api/v1/organizations/{org}/crawl-nodes)
cargo run -p crawl-cli -- worker --org my-org --node laptop-1 --api-url https://anchorgenius.com --token "$AG_TOKEN"

# Native Rune desktop client (opens $XDG_DATA_HOME/anchorgenius-crawl/crawl.db by default)
cargo test --manifest-path clients/rune/Cargo.toml --locked
cargo build --release --manifest-path clients/rune/Cargo.toml --locked
cargo run --manifest-path clients/rune/Cargo.toml
cargo run --manifest-path clients/rune/Cargo.toml -- --scene seeded --snap ./preview.png
```

Note: `ag-crawl` does not read `AG_TOKEN` automatically; pass `--token` explicitly. For `--render-js` and PDF report export, Chrome, Chromium, or Microsoft Edge is auto-detected on Linux, macOS, and Windows (set `ANCHORGENIUS_CHROME_BIN` to override).

When a crawl starts on a public site, `--render-js` keeps Chrome on public addresses. Chrome then uses a small local proxy that checks every address. It does not use `HTTP_PROXY` or `HTTPS_PROXY`. Pages load directly from your computer.

The org worker (`ag-crawl worker`) opens only public addresses, even when a job names a local one.

## Packaging, dev ship, and container worker

- **Nix:** `flake.nix` exposes `packages.<system>.ag-crawl-rune` (default), `packages.<system>.ag-crawl`, and `devShells.<system>.default`.
- **Local Dev desktop install (isolated from Release):** `./scripts/install-dev.sh [--no-build] [--launch] [--uninstall]` builds and installs `AnchorGenius Crawl (Dev)` (`ag-crawl-rune-dev`, `ag-crawl-dev`, distinct navy/gold `DEV` icon, separate `anchorgenius-crawl-dev` data directory) so it never conflicts with an installed release package.
- **Linux dev host sync:** `./scripts/ship-dev.sh <ssh-host> [--no-build] [--with-db] [--launch]` updates NixOS hosts via `nix profile` and supports non-NixOS Linux hosts via remote native `cargo build` and `~/.local` install.
- **Automatic desktop update notifications:** Released desktop builds check GitHub Releases on launch and every 6 hours (with ETag `304` caching) and show a dismissible update ribbon with a platform download link. Manage or trigger checks manually under `Settings`.
- **Container worker:** `Dockerfile` builds a slim Debian image shipping `/usr/local/bin/ag-crawl` as non-root user `crawler` (uid 10001). Mount a uid-10001-writable volume at `/data` (or pass `--db /tmp/crawl.db`). Chromium is not bundled in the container image.
- **Desktop installers & release bundles:** `.github/workflows/release.yml` and scripts under `packaging/` publish Windows Setup installer (`-setup.exe`), standalone Windows desktop `.exe`, portable Windows `.zip`, macOS Apple Silicon `.dmg` (with `Applications` drag-to-install link), Linux `.deb`, `.rpm`, `.AppImage`, and `.tar.gz`, standalone cross-platform CLI archives, and `SHA256SUMS.txt` on every tagged release (`v*`). Homebrew and Winget manifests in `packaging/` are templates ready for tap or registry publishing.

## Connect to AnchorGenius Cloud

Want 28-day Search Console clicks on every crawl row, competing-page alerts, and Claude or ChatGPT access? [Create an AnchorGenius account](https://anchorgenius.com/register) and follow the [Cloud sync guide](https://anchorgenius.com/docs/crawl/cloud-sync). Uploading local crawls spends zero fetch credits.

## License

MIT. See [LICENSE](LICENSE) and [CONTRIBUTING.md](CONTRIBUTING.md).
