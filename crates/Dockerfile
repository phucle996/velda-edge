FROM rust:1.98-slim-bookworm AS builder

ARG TARGET_CPU=x86-64-v3
ENV RUSTFLAGS="-C target-cpu=${TARGET_CPU}"

WORKDIR /app
COPY .cargo/ ./.cargo/
COPY Cargo.toml Cargo.lock ./
COPY crates/ ./crates/
RUN cargo build --release -p velda-edge -p velda-sync && \
    strip target/release/velda-edge target/release/velda-sync

FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    curl \
    && rm -rf /var/lib/apt/lists/*

RUN groupadd -r -g 10001 velda && useradd -r -u 10001 -g velda -s /bin/false velda

WORKDIR /var/lib/velda
COPY --from=builder /app/target/release/velda-edge /usr/local/bin/velda-edge
COPY --from=builder /app/target/release/velda-sync /usr/local/bin/velda-sync

RUN mkdir -p /var/lib/velda/staging /run/velda && \
    chown -R velda:velda /var/lib/velda /run/velda

ENV VELDA_STORAGE_DIR=/var/lib/velda \
    VELDA_STAGING_DIR=/var/lib/velda/staging \
    VELDA_SOCKET_PATH=/run/velda/edge.sock

EXPOSE 80 443/tcp 443/udp

USER velda:velda

ENTRYPOINT ["/usr/local/bin/velda-edge"]
