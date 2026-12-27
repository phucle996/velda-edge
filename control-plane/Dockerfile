# syntax=docker/dockerfile:1
# Stage 1: React Console Builder (architecture-independent static bundle)
FROM --platform=$BUILDPLATFORM node:24-alpine AS ui-builder
WORKDIR /app/ui
COPY ui/package*.json ./
RUN --mount=type=cache,id=velda-npm,target=/root/.npm npm ci
COPY ui/ ./
RUN npm run build

# Stage 2: Rust velda-container CLI (required by velda-cp for Wasm AOT validation & simulation)
FROM --platform=$BUILDPLATFORM rust:1.100-slim-bookworm AS container-builder

ARG BUILDARCH
ARG TARGETARCH
ARG TARGET_CPU=""

RUN apt-get update && apt-get install -y --no-install-recommends \
    make \
    pkg-config \
    && if [ "${TARGETARCH}" != "${BUILDARCH}" ]; then \
         if [ "${TARGETARCH}" = "arm64" ]; then \
           apt-get install -y --no-install-recommends gcc-aarch64-linux-gnu libc6-dev-arm64-cross; \
         elif [ "${TARGETARCH}" = "amd64" ]; then \
           apt-get install -y --no-install-recommends gcc-x86-64-linux-gnu libc6-dev-amd64-cross; \
         fi; \
       fi \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY .cargo/ ./.cargo/
COPY Cargo.toml Cargo.lock ./
COPY crates/ ./crates/

RUN --mount=type=cache,id=velda-cargo-reg,target=/usr/local/cargo/registry \
    --mount=type=cache,id=velda-cargo-git,target=/usr/local/cargo/git \
    --mount=type=cache,id=velda-ctr-target-${TARGETARCH}-${TARGET_CPU},target=/app/target \
    set -eu; \
    case "${TARGETARCH}" in \
      amd64) \
        RUST_TARGET="x86_64-unknown-linux-gnu"; \
        CPU="${TARGET_CPU:-x86-64-v2}"; \
        export RUSTFLAGS="-C target-cpu=${CPU}"; \
        if [ "${BUILDARCH}" != "amd64" ]; then \
          export CC_x86_64_unknown_linux_gnu=x86_64-linux-gnu-gcc; \
          export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc; \
        fi ;; \
      arm64) \
        RUST_TARGET="aarch64-unknown-linux-gnu"; \
        if [ -n "${TARGET_CPU}" ] && [ "${TARGET_CPU}" != "generic" ]; then \
          export RUSTFLAGS="-C target-cpu=${TARGET_CPU}"; \
        else \
          unset RUSTFLAGS || true; \
        fi; \
        if [ "${BUILDARCH}" != "arm64" ]; then \
          export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc; \
          export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc; \
        fi ;; \
      *) \
        echo "Unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;; \
    esac; \
    rustup target add "${RUST_TARGET}"; \
    cargo build --release --target "${RUST_TARGET}" -p velda-container; \
    mkdir -p /out; \
    cp "target/${RUST_TARGET}/release/velda-container" /out/velda-container

# Stage 3: Go Control Plane Builder
FROM --platform=$BUILDPLATFORM golang:1.27-bookworm AS go-builder

ARG TARGETOS=linux
ARG TARGETARCH=amd64
ARG VERSION=dev

WORKDIR /app
COPY control-plane/go.mod control-plane/go.sum ./control-plane/
RUN --mount=type=cache,id=velda-gomod,target=/go/pkg/mod \
    cd control-plane && go mod download
COPY control-plane/ ./control-plane/
COPY --from=ui-builder /app/control-plane/internal/console/dist ./control-plane/internal/console/dist
RUN --mount=type=cache,id=velda-gomod,target=/go/pkg/mod \
    --mount=type=cache,id=velda-gobuild,target=/root/.cache/go-build \
    cd control-plane && \
    CGO_ENABLED=0 GOOS="${TARGETOS}" GOARCH="${TARGETARCH}" \
    go build -buildvcs=false -trimpath -ldflags="-s -w -X main.version=${VERSION}" \
    -o /app/velda-cp ./cmd && \
    mkdir -p /rootfs/var/lib/velda-cp

# Stage 4: Production Runtime (Distroless, zero shell, non-root UID 65532)
FROM gcr.io/distroless/cc-debian12:nonroot

WORKDIR /var/lib/velda-cp
COPY --from=go-builder --chown=65532:65532 /rootfs/ /
COPY --from=go-builder /app/velda-cp /usr/local/bin/velda-cp
COPY --from=container-builder /out/velda-container /usr/local/bin/velda-container

ENV VELDA_CONTAINER_BIN=/usr/local/bin/velda-container \
    VELDA_CP_SQLITE_PATH=/var/lib/velda-cp/velda-cp.db \
    GIN_MODE=release

EXPOSE 8080 8443

USER 65532:65532

ENTRYPOINT ["/usr/local/bin/velda-cp"]
