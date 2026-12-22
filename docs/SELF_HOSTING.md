# Velda Edge — Standardized Self-Hosting & Operations Guide

Velda Edge uses **one consistent 5-step operational model** across every environment (single-host VM, Docker Compose, and multi-node split Control Plane + stateless Edge nodes):

```text
1. keygen (3-tier keys)  ──▶  2. configure (.env)  ──▶  3. install / up  ──▶  4. verify  ──▶  5. backup / restore
```

Control Plane (`velda-cp`) is **stateless** with respect to Data Plane fleets: `velda-sync` pulls signed/versioned immutable releases over HTTP(S)/mTLS, compiles binary LKG artifacts into `/var/lib/velda`, and signals `velda-edge` over Unix domain socket `/run/velda/edge.sock`. Edge nodes boot and serve autonomously from LKG even when Control Plane is offline.

---

## 1. The 3-Tier Cryptographic Key Model

Every deployment starts with `velda-edge keygen --out <dir>`, which produces three files:

| File | Mode | Mounted On | Purpose |
|---|---|---|---|
| `cp-local.key` | `0400` | **Control Plane only** (`VELDA_CP_LOCAL_KEY_FILE`) | AES-256-GCM encryption of Control Plane IAM/OIDC/TOTP/Copilot secrets at rest |
| `dp-seal.pub` | `0644` | **Control Plane only** (`VELDA_DP_SEAL_PUB_FILE`) | X25519 public key used by Control Plane to seal Data Plane secrets (`vseal:v1:`) |
| `dp-seal.key` | `0400` | **Data Plane only** (`VELDA_DP_SEAL_KEY_FILE`) | X25519 private key used by `velda-edge` to unseal ETP/TLS/Container secrets strictly in RAM |

**Zero-trust invariant for multi-node deployments**:
- Never copy `dp-seal.key` onto a dedicated Control Plane host.
- Never copy `cp-local.key` onto a dedicated Edge node.
- Back up all three files offline in an encrypted archive (`velda-ctl.sh backup --encrypt`). Losing `cp-local.key` or `dp-seal.key` makes sealed DB secrets permanently unreadable.

---

## 2. Environment A — Single-Host Linux VM / Bare Metal (`systemd`)

Best for personal clouds, staging, and single-region self-hosting (SQLite embedded DB, zero external dependencies).

```bash
# 1. Build UI + velda-cp + velda-container + velda-sync + velda-edge
./deploy/velda-ctl.sh build

# 2. Install full stack (auto-generates 3-tier keys, random admin password,
#    mints least-privilege releases:sync token, applies 99-velda.conf sysctl,
#    and enables velda-cp, velda-edge, velda-sync)
sudo ./deploy/velda-ctl.sh install --role all

# 3. Check health
sudo ./deploy/velda-ctl.sh status
```

To use **PostgreSQL** instead of SQLite on the same host, pass `--db-url`:

```bash
sudo ./deploy/velda-ctl.sh install --role all \
  --db-url "postgres://velda:STRONG_PASS@127.0.0.1:5432/velda_cp?sslmode=disable"
```

### In-Place Upgrade (Zero Key/Config Touch)

```bash
./deploy/velda-ctl.sh build
sudo ./deploy/velda-ctl.sh upgrade --role all
```

---

## 3. Environment B — Production Multi-Node (Split Control Plane HA + Stateless Edge Fleet)

Control Plane replicas share PostgreSQL (`LISTEN/NOTIFY` cache invalidation). Edge nodes are completely stateless and pull from the Control Plane sync port (`:8443`).

### Step 1: Generate 3-Tier Keys on a Trusted Operator Machine

```bash
./deploy/velda-ctl.sh build
./deploy/velda-ctl.sh keygen --out ./velda-keys
```

### Step 2: Provision Control Plane Host(s)

Copy **only** `cp-local.key` (`0400`) and `dp-seal.pub` (`0644`) to `/etc/velda/keys/` on each Control Plane host, then install:

```bash
sudo ./deploy/velda-ctl.sh install --role control-plane \
  --db-url "postgres://velda:STRONG_PASS@pg.internal:5432/velda_cp?sslmode=require"
```

Enable HTTPS + mTLS in `/etc/velda/velda-cp.env` (see [`deploy/env/velda-cp.env.example`](../deploy/env/velda-cp.env.example)) and create a scoped `releases:sync` API token in **Console → Users & Access → API Tokens**.

### Step 3: Provision Stateless Edge Node(s)

Copy **only** `dp-seal.key` (`0400`) to `/etc/velda/keys/dp-seal.key` on each Edge node, then install:

```bash
sudo ./deploy/velda-ctl.sh install --role edge \
  --cp-endpoint "https://cp.internal:8443/api/v1/sync/snapshot" \
  --sync-key "<api_key>" \
  --sync-secret "<api_secret>"
```

Each Edge node compiles LKG binaries independently under `/var/lib/velda` and exposes Prometheus metrics for external fleet monitoring.

---

## 4. Environment C — Docker Compose (2 Distroless Containers)

Ideal for quick self-hosting or CI/sandbox environments. Cryptographic separation is enforced via separate Docker volumes (`velda-cp-keys` vs `velda-dp-keys`) running on non-root distroless images (`UID 65532`).

```bash
# 1. (Production) Configure .env from template and set a strong VELDA_CP_ADMIN_PASSWORD
cp deploy/docker/.env.example .env
$EDITOR .env

# 2a. First-time bootstrap (single-node SQLite stack)
./deploy/docker/init.sh

# 2b. Subsequent starts / restarts
docker compose up -d

# 2c. Select a CPU-optimized edition (e.g. AVX2/BMI2 Cloud Performance)
VELDA_IMAGE_TAG=latest-amd64-v3 ./deploy/docker/init.sh

# 2d. Or layer PostgreSQL HA stack
docker compose -f docker-compose.yml -f deploy/docker/docker-compose.ha.yml up -d
```

What `./deploy/docker/init.sh` automates cleanly on first boot (leaving only **2 containers** in `docker ps -a`):
1. Runs an ephemeral `velda-init` container (`--rm`) to generate the 3-tier keyset into isolated volumes (`cp-local.key` + `dp-seal.pub` for `velda-cp`; `dp-seal.key` for `velda-edge`) owned by `65532:65532`.
2. Starts `velda-cp` (distroless, zero shell, embedded React Console on `:8080`, Sync port on `:8443`, `/usr/local/bin/velda-container`) and waits for `/usr/local/bin/velda-cp healthcheck`.
3. Runs an ephemeral `velda-init` container (`--rm`) to log in via `/api/v1/auth/login` and mint a least-privilege `releases:sync` API token via `/api/v1/auth/tokens` (full RBAC & audit trail) into `velda-sync-auth`.
4. Starts `velda-edge` (distroless, running `velda-edge` + companion `velda-sync` over local `/run/velda/edge.sock` and `/var/lib/velda`).

---

## 5. Standard Backup & Disaster Recovery Procedure

All configuration history, releases, IAM/RBAC, ETP definitions, and zstd-compressed `.wasm` container artifacts live inside the Control Plane database (`velda-cp.db` or PostgreSQL). Paired with the 3-tier keys, one archive is sufficient for complete cold recovery.

### Create a Verified, Encrypted Backup

```bash
# Interactive passphrase prompt (or export VELDA_BACKUP_PASSPHRASE in cron/CI)
sudo ./deploy/velda-ctl.sh backup --out /var/backups/velda --encrypt
```

Contents of `velda-backup-<UTC>.tar.gz.enc`:
- `db/velda-cp.db` (SQLite online `.backup`) or `db/velda-cp.pgdump` (`pg_dump --format=custom`) — includes all `container_artifacts` `.wasm` binaries.
- `etc/keys/` (`cp-local.key`, `dp-seal.pub`, `dp-seal.key`), `etc/certs/`, and `etc/*.env`.
- `lkg/` compiled `.bin` snapshots and cached `.wasm` blobs for immediate Data Plane recovery.
- `manifest.txt` and `SHA256SUMS` for cryptographic tamper verification.

### Restore from Backup

```bash
sudo ./deploy/velda-ctl.sh restore --archive /var/backups/velda/velda-backup-20261214T000000Z.tar.gz.enc
```

Restore automatically:
1. Decrypts the archive (when `*.enc`).
2. Verifies every file against `SHA256SUMS` before touching live state.
3. Stops running Velda services.
4. Restores keys (`0400`/`0644`), env files (`0640`), database (SQLite or `pg_restore --clean --if-exists`), and LKG cache.
5. Restarts services and checks `/healthz`.

### Key Rotation (Zero-Downtime)
- **Control Plane local key**: set `VELDA_CP_SECRET_KEY_PREV` to the old key while switching `VELDA_CP_LOCAL_KEY_FILE` to the new key, then trigger **Settings → Rekey Secrets** (`POST /api/v1/config/rekey`).
- **Data Plane seal key**: add the previous private key to `VELDA_DP_SEAL_KEY_PREV_FILES` on Edge nodes, update `VELDA_DP_SEAL_PUB_FILE` on Control Plane, re-publish/rekey, and remove the old key once all Edge nodes have synced.
