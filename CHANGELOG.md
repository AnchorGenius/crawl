# Changelog

All notable changes to AnchorGenius Crawl are documented in this file.

## [Unreleased]

## [0.1.0] - 2026-12-13

- Added UI-agnostic Rust core workspace: `crawl-engine` (async HTTP/2 crawler, manual redirect tracing, `robots.txt` and sitemap XML discovery, HTML/meta/link/JSON-LD extraction, gzipped raw HTML snapshots, and lazy Chrome/Chromium JS rendering), `crawl-store` (SQLite WAL storage, virtual-table queries, run diffs, CSV export, and cloud overlays), `crawl-sync` (ADR-0033 upload, overlay pull, and org slice leases), `crawl-app-api`, and `crawl-cli` (`ag-crawl`).
- Added isolated OpenCode Rune native GPU desktop client (`clients/rune`) with Inkwake light and dark palettes, 10k+ row virtualized table scrolling, sortable columns, local diff view, JS rendering toggle, CSV export, and non-intrusive AnchorGenius Cloud unlock actions.
- Added cross-platform CI/release workflows, headless Docker worker image, and packaging templates for macOS, Homebrew, Linux, and Winget.
