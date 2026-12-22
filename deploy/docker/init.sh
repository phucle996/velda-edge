#!/usr/bin/env bash
set -euo pipefail

# One-shot bootstrap for the 2-container Velda Edge Docker Compose stack.
# Runs ephemeral `velda-init` containers with `--rm` to generate 3-tier keys
# and mint a least-privilege `releases:sync` token via the Control Plane API,
# leaving only `velda-cp` and `velda-edge` running.

COMPOSE_CMD=(docker compose "$@")

echo "[1/4] Initializing 3-tier keyset (ephemeral velda-init)..."
"${COMPOSE_CMD[@]}" run --rm --user 0:0 velda-init init-keygen

echo "[2/4] Starting Control Plane (velda-cp)..."
"${COMPOSE_CMD[@]}" up -d --wait velda-cp

echo "[3/4] Minting least-privilege releases:sync token via API (ephemeral velda-init)..."
"${COMPOSE_CMD[@]}" run --rm velda-init init-sync

echo "[4/4] Starting Data Plane (velda-edge + companion sync)..."
"${COMPOSE_CMD[@]}" up -d velda-edge

echo ""
"${COMPOSE_CMD[@]}" ps
