# syntax=docker/dockerfile:1
FROM --platform=$BUILDPLATFORM rust:1.99-slim-bookworm AS builder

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
    --mount=type=cache,id=velda-edge-target-${TARGETARCH}-${TARGET_CPU},target=/app/target \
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
    cargo build --release --target "${RUST_TARGET}" -p velda-edge -p velda-sync; \
    mkdir -p /out /rootfs/var/lib/velda/staging /rootfs/run/velda; \
    cp "target/${RUST_TARGET}/release/velda-edge" /out/velda-edge; \
    cp "target/${RUST_TARGET}/release/velda-sync" /out/velda-sync

FROM gcr.io/distroless/cc-debian12:debug-nonroot

WORKDIR /var/lib/velda
COPY --from=builder --chown=65532:65532 /rootfs/ /
COPY --from=builder /out/velda-edge /usr/local/bin/velda-edge
COPY --from=builder /out/velda-sync /usr/local/bin/velda-sync
COPY --chmod=0755 deploy/docker/edge-entrypoint.sh /usr/local/bin/velda-entrypoint.sh

ENV VELDA_STORAGE_DIR=/var/lib/velda \
    VELDA_STAGING_DIR=/var/lib/velda/staging \
    VELDA_SOCKET_PATH=/run/velda/edge.sock

EXPOSE 80 443/tcp 443/udp

USER 65532:65532

ENTRYPOINT ["/usr/local/bin/velda-entrypoint.sh"]
