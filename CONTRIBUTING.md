# Contributing to AnchorGenius Crawl

Thank you for helping improve AnchorGenius Crawl. Local crawling is free and open source under the MIT license with no URL limits.

## Architecture boundary

Keep every UI client under `clients/` strictly decoupled from crawler, storage, and HTTP internals:

- UI clients may depend only on `crates/crawl-app-api`.
- Never add `crawl-engine`, `crawl-store`, `crawl-sync`, `rusqlite`, or `reqwest` directly to `clients/*`.
- Keep `clients/rune/` excluded from the root `Cargo.toml` workspace so framework `[patch.crates-io]` overrides stay isolated from the core crates, CLI, and headless worker.

## Local development

Use Nix (`nix develop`) or a current stable Rust toolchain:

```bash
# Core workspace tests and clippy
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Rune desktop client tests, clippy, and headless snapshot
cargo test --manifest-path clients/rune/Cargo.toml
cargo clippy --manifest-path clients/rune/Cargo.toml --all-targets -- -D warnings
cargo run --manifest-path clients/rune/Cargo.toml -- --scene seeded --snap ./seeded.png
```

## Pull request guidelines

- Add unit or integration tests for behavior changes.
- Keep user-facing text short and plain.
- Do not include secrets, tokens, or real customer crawl data in fixtures or tests.
- Open an issue first before proposing new UI client frameworks or changes to the `crawl-app-api` contract.
