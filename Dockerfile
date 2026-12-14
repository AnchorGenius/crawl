# syntax=docker/dockerfile:1

FROM rust:1-bookworm AS builder

WORKDIR /src

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates

RUN cargo build --release -p crawl-cli --locked \
 && strip /src/target/release/ag-crawl

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --create-home --uid 10001 crawler

COPY --from=builder /src/target/release/ag-crawl /usr/local/bin/ag-crawl

USER crawler
WORKDIR /data

VOLUME ["/data"]

ENTRYPOINT ["ag-crawl", "--db", "/data/crawl.db"]
CMD ["--help"]
