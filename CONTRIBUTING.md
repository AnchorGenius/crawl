# Contributing to AnchorGenius Crawl

Thank you for helping improve AnchorGenius Crawl. Local crawling is free and open source under the MIT license with no paywall URL cap.

Full user and Cloud Sync documentation lives at [anchorgenius.com/docs/crawl](https://anchorgenius.com/docs/crawl). Agent contributors should also read [AGENTS.md](AGENTS.md).

## Architecture boundary

Keep every UI client under `clients/` strictly decoupled from crawler, storage, and HTTP internals:

- UI clients may depend only on `crates/crawl-app-api`.
- Never add `crawl-engine`, `crawl-store`, `crawl-sync`, `rusqlite`, or `reqwest` directly to `clients/*`.
- Keep `clients/rune/` excluded from the root `Cargo.toml` workspace so framework `[patch.crates-io]` overrides stay isolated from the core crates, CLI, and headless worker.

## Local development

Use Nix (`nix develop`) or a current stable Rust toolchain.

If you build `clients/rune` on Linux outside Nix, install the required system development packages first: `pkg-config`, `cmake`, `clang`, `libssl-dev`, `libxkbcommon-dev`, `libwayland-dev`, `libvulkan-dev`, `libfontconfig1-dev`, `libx11-dev`, `libxcursor-dev`, `libxi-dev`, `libxrandr-dev`, and `libxcb1-dev`.

Run the same `--locked` checks enforced by CI:

```bash
# Core workspace tests and clippy
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings

# Rune desktop client tests, clippy, and headless snapshots
cargo test --manifest-path clients/rune/Cargo.toml --locked
cargo clippy --manifest-path clients/rune/Cargo.toml --all-targets --locked -- -D warnings
cargo run --manifest-path clients/rune/Cargo.toml -- --scene seeded --snap ./seeded.png
```

Useful desktop development flags:

- `--demo-content`, `--demo-content-dark`, `--demo-schema`, `--demo-schema-dark`: launch interactive demo workspaces seeded with rich content or schema fixtures.
- `--scene <name> --snap <out.png>`: render any registered scene (`seeded`, `dark`, `page-detail`, `page-content`, `page-schema`, `page-history`, `cutaway`, `flow`, `split-compare`, etc.) headlessly to PNG.
- `ANCHORGENIUS_CHROME_BIN`: override Chrome or Chromium binary detection when testing `--render-js` locally (required on Windows today).

When bumping the `anomalyco/rune` git revision in `clients/rune/Cargo.toml`, update `outputHashes."rune-0.0.1"` in `flake.nix` as well so Nix builds stay in sync.

## Pull request guidelines

- Add unit or integration tests for behavior changes.
- Keep user-facing text short and plain, with no em dashes.
- Do not include secrets, tokens, hostnames, or real customer crawl data in fixtures or tests.
- Open an issue first before proposing new UI client frameworks or changes to the `crawl-app-api` contract.
