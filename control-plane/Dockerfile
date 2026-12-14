# Stage 1: React Console Builder
FROM node:26-alpine AS ui-builder
WORKDIR /app/ui
COPY ui/package*.json ./
RUN npm ci
COPY ui/ ./
RUN npm run build

# Stage 2: Rust velda-container CLI (required by velda-cp for Wasm AOT validation & simulation)
FROM rust:1.98-slim-bookworm AS container-builder
WORKDIR /app
COPY .cargo/ ./.cargo/
COPY Cargo.toml Cargo.lock ./
COPY crates/ ./crates/
RUN cargo build --release -p velda-container && \
    strip target/release/velda-container

# Stage 3: Go Control Plane Builder
FROM golang:1.27-bookworm AS go-builder
WORKDIR /app
COPY control-plane/go.mod control-plane/go.sum ./control-plane/
RUN cd control-plane && go mod download
COPY control-plane/ ./control-plane/
COPY --from=ui-builder /app/control-plane/internal/console/dist ./control-plane/internal/console/dist
RUN cd control-plane && CGO_ENABLED=0 go build -buildvcs=false -trimpath -ldflags="-s -w" -o /app/velda-cp ./cmd

# Stage 4: Production Runtime
FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    curl \
    && rm -rf /var/lib/apt/lists/*

RUN groupadd -r -g 10001 velda && useradd -r -u 10001 -g velda -s /bin/false velda

WORKDIR /var/lib/velda-cp
COPY --from=go-builder /app/velda-cp /usr/local/bin/velda-cp
COPY --from=container-builder /app/target/release/velda-container /usr/local/bin/velda-container

RUN mkdir -p /var/lib/velda-cp && chown -R velda:velda /var/lib/velda-cp

ENV VELDA_CONTAINER_BIN=/usr/local/bin/velda-container \
    VELDA_CP_SQLITE_PATH=/var/lib/velda-cp/velda-cp.db \
    GIN_MODE=release

EXPOSE 8080 8443

USER velda:velda

ENTRYPOINT ["/usr/local/bin/velda-cp"]
