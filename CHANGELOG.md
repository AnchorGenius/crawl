# Changelog

All notable changes to AnchorGenius Crawl are documented in this file.

## [Unreleased]

- **Sounding Desk desktop workspace:** Added the Crawls Hub with Site Silhouettes, three-level structural navigation (`Crawls > Host > Template > Page`), up to 10 deduplicated workspace tabs, Smart Tabs vs In-Place settings, `Alt+Left`/`Alt+Right` history, Master-Detail and side-by-side Split View with signed `PageComparisonDelta`, 5 Optical Lenses (`Structure`, `Hydration`, `Flow` + live `What-If Bridge` simulator, `Demand`, `Bridges`), Activity Log drawer, Settings modal, 4-tier responsive layout, and always-visible themed scrollbars.
- **Crawl presets & Live Weirs:** Added `Conservative` (safe default: 250 pages, depth 5, 2 workers, 1.5 req/s), `Balanced`, `Fast`, and `Unlimited` presets plus live mid-crawl Weir exclusion patterns for faceted query traps.
- **Six-tab Page Detail & Needs Attention drawers:** Added health score gauge, Signal-vs-Silence contract strip, expandable Needs Attention drawers (`WHAT THIS MEANS`, `EVIDENCE`, `HOW TO FIX`), concrete missing-alt image evidence (Body vs Chrome location, src, dimensions), 8 typed follow-up actions, SERP snippet preview, collapsible technical metadata, shortest crawl path from `D0`, and single-URL live re-fetch.
- **Content Structure & Template Content Blueprint:** Added deterministic DOM content boundary isolation, boilerplate stripping, signal-to-chrome ratio, 11 content lints, AI Passage Readiness score, Flesch readability, term alignment, Document Flow minimap, interactive highlighted heading tree, section-level diffs, and template consensus H2/H3 blueprints.
- **Schema & Rich Data Inspector & Template Schema Blueprint:** Added offline extraction for JSON-LD (with line/col syntax diagnostics), Microdata, RDFa, OpenGraph, Twitter Cards, `hreflang` (BCP-47 + `x-default`), and RSS/Atom/JSON feeds; validation across 14 Schema.org Rich Result families; 5 1:1 HTML parity checks; filterable Entity Graph; schema diffs; and template coverage blueprints.
- **HTTP Link Statuses & Live HEAD Probing:** Added 3-tier link status resolution (`CrawledRun`, `HeadProbe`, `PreviousRun`), `link_probes` SQLite table, bounded post-crawl outlink probing, 6 outlink filters, and on-demand `Check Unchecked` live `HEAD` probing (with `GET` fallback) in Outgoing Links.
- **Longitudinal Page History:** Added multi-crawl per-URL history with 4 GPU sparklines (TTFB, words, inlinks/depth, issues), run-by-run field/section/schema diff timeline, and one-click split run comparison.
- **Storage, packaging & tooling:** Added XDG default desktop DB path (`$XDG_DATA_HOME/anchorgenius-crawl/crawl.db`), native non-blocking CSV save dialog (`rfd`), non-NixOS Linux support in `scripts/ship-dev.sh`, and hosted user docs at `https://anchorgenius.com/docs/crawl`.

## [0.1.0] - 2026-12-13

- Added UI-agnostic Rust core workspace: `crawl-engine` (async HTTP/2 crawler, manual redirect tracing, `robots.txt` and sitemap XML discovery, HTML/meta/link/JSON-LD extraction, gzipped raw HTML snapshots, and headless Chrome/Chromium JS rendering), `crawl-store` (SQLite WAL storage, virtual-table queries, run diffs, CSV export, and cloud overlays), `crawl-sync` (raw HTML upload, overlay pull, and org slice leases), `crawl-app-api`, and `crawl-cli` (`ag-crawl`).
- Added isolated OpenCode Rune native GPU desktop client (`clients/rune`) with Inkwake light and dark palettes, 10k+ row virtualized table scrolling, sortable columns, local diff view, JS rendering toggle, CSV export, and non-intrusive AnchorGenius Cloud unlock actions.
- Added cross-platform CI/release workflows, headless container worker image, and packaging templates for macOS, Homebrew, Linux, and Winget.
