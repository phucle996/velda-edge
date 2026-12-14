#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

INSTALL_BIN_DIR="/usr/local/bin"
ETC_DIR="/etc/velda"
KEYS_DIR="/etc/velda/keys"
CP_STATE_DIR="/var/lib/velda-cp"
DP_STATE_DIR="/var/lib/velda"
RUN_DIR="/run/velda"
SYSTEMD_DIR="/etc/systemd/system"
VELDA_USER="velda"
VELDA_GROUP="velda"

log()  { printf '[velda-ctl] %s\n' "$*"; }
warn() { printf '[velda-ctl] WARN: %s\n' "$*" >&2; }
die()  { printf '[velda-ctl] ERROR: %s\n' "$*" >&2; exit 1; }

require_root() {
  if [[ "${EUID}" -ne 0 ]]; then
    die "This command requires root privileges (run with sudo)."
  fi
}

require_cmd() {
  command -v "$1" >/dev/null 2>&1 || die "Required command not found: $1"
}

usage() {
  cat <<'EOF'
Velda Edge — Unified Self-Host Lifecycle Tool

Usage:
  deploy/velda-ctl.sh <command> [options]

Commands:
  build
      Build React UI, Go velda-cp, and Rust binaries (velda-container, velda-sync, velda-edge)
      into target/release/.

  keygen --out <dir> [--force]
      Generate the 3-tier cryptographic keyset (cp-local.key, dp-seal.pub, dp-seal.key).

  install --role <all|control-plane|edge> [options]
      Install binaries, hardened systemd units, 3-tier keys, sysctl tuning, and bootstrap services.
      Options:
        --role <all|control-plane|edge>   Deployment role (default: all)
        --bin-dir <dir>                   Directory containing built binaries (default: target/release)
        --db-url <postgres://...>         Use PostgreSQL HA instead of embedded SQLite (control-plane/all)
        --admin-user <name>               Bootstrap admin username (default: admin)
        --admin-pass <password>           Bootstrap admin password (auto-generated if omitted)
        --cp-endpoint <url>               Sync snapshot URL for edge role (e.g. https://cp:8443/api/v1/sync/snapshot)
        --sync-key <key>                  Pre-created releases:sync API key (edge role)
        --sync-secret <secret>            Pre-created releases:sync API secret (edge role)
        --force-keys                      Regenerate keys even if existing key files are present

  upgrade --role <all|control-plane|edge> [--bin-dir <dir>]
      Upgrade binaries and systemd unit files in place without modifying keys, env, or database.

  status
      Show installed systemd service health, key permissions, and Control Plane /healthz.

  backup --out <dir> [--encrypt]
      Create a consistent, SHA-256-verified backup archive of DB (including .wasm artifacts),
      3-tier keys, TLS certs, env files, and LKG artifacts.
      With --encrypt, encrypts the archive using AES-256-CBC + PBKDF2 (reads VELDA_BACKUP_PASSPHRASE
      or prompts interactively).

  restore --archive <path>
      Verify SHA-256 manifest, decrypt if *.enc, stop services, restore keys/env/DB, and restart.
EOF
}

ensure_user_and_dirs() {
  local role="$1"
  if ! getent group "${VELDA_GROUP}" >/dev/null 2>&1; then
    groupadd --system "${VELDA_GROUP}"
  fi
  if ! id -u "${VELDA_USER}" >/dev/null 2>&1; then
    useradd --system --gid "${VELDA_GROUP}" --shell /usr/sbin/nologin --home-dir "${DP_STATE_DIR}" --no-create-home "${VELDA_USER}"
  fi

  install -d -m 0750 -o root -g "${VELDA_GROUP}" "${ETC_DIR}" "${KEYS_DIR}"
  if [[ "${role}" == "all" || "${role}" == "control-plane" ]]; then
    install -d -m 0750 -o "${VELDA_USER}" -g "${VELDA_GROUP}" "${CP_STATE_DIR}"
  fi
  if [[ "${role}" == "all" || "${role}" == "edge" ]]; then
    install -d -m 0750 -o "${VELDA_USER}" -g "${VELDA_GROUP}" "${DP_STATE_DIR}" "${DP_STATE_DIR}/staging" "${RUN_DIR}"
  fi
}

apply_sysctl() {
  if [[ -f "${REPO_ROOT}/99-velda.conf" ]]; then
    install -m 0644 "${REPO_ROOT}/99-velda.conf" /etc/sysctl.d/99-velda.conf
    if command -v sysctl >/dev/null 2>&1; then
      sysctl --system >/dev/null 2>&1 || warn "Some sysctl keys in 99-velda.conf were skipped (container/VM kernel restrictions)."
    fi
  fi
}

cmd_build() {
  require_cmd npm
  require_cmd go
  require_cmd cargo

  log "Building React Console UI..."
  (cd "${REPO_ROOT}/ui" && npm ci && npm run build)

  mkdir -p "${REPO_ROOT}/target/release"
  log "Building Go Control Plane (velda-cp)..."
  (cd "${REPO_ROOT}/control-plane" && CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o "${REPO_ROOT}/target/release/velda-cp" ./cmd)

  log "Building Rust binaries (velda-container, velda-sync, velda-edge)..."
  (cd "${REPO_ROOT}" && cargo build --release -p velda-container -p velda-sync -p velda-edge)

  ls -lh \
    "${REPO_ROOT}/target/release/velda-cp" \
    "${REPO_ROOT}/target/release/velda-container" \
    "${REPO_ROOT}/target/release/velda-sync" \
    "${REPO_ROOT}/target/release/velda-edge"
  log "Build complete."
}

find_edge_binary() {
  local bin_dir="${1:-${REPO_ROOT}/target/release}"
  if [[ -x "${bin_dir}/velda-edge" ]]; then
    printf '%s\n' "${bin_dir}/velda-edge"
  elif [[ -x "${INSTALL_BIN_DIR}/velda-edge" ]]; then
    printf '%s\n' "${INSTALL_BIN_DIR}/velda-edge"
  else
    die "velda-edge binary not found in ${bin_dir} or ${INSTALL_BIN_DIR}. Run 'deploy/velda-ctl.sh build' first."
  fi
}

cmd_keygen() {
  local out_dir=""
  local force_flag=""
  local bin_dir="${REPO_ROOT}/target/release"
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --out|-o) out_dir="$2"; shift 2 ;;
      --force|-f) force_flag="--force"; shift ;;
      --bin-dir) bin_dir="$2"; shift 2 ;;
      *) die "Unknown option for keygen: $1" ;;
    esac
  done
  [[ -n "${out_dir}" ]] || die "keygen requires --out <dir>"
  local edge_bin
  edge_bin="$(find_edge_binary "${bin_dir}")"
  if [[ -n "${force_flag}" ]]; then
    "${edge_bin}" keygen --out "${out_dir}" --force
  else
    "${edge_bin}" keygen --out "${out_dir}"
  fi
}

generate_secret_password() {
  if command -v openssl >/dev/null 2>&1; then
    openssl rand -base64 24 | tr -d '/+=' | head -c 24
  else
    tr -dc 'A-Za-z0-9' </dev/urandom | head -c 24
  fi
}

mint_sync_token() {
  local admin_url="$1"
  local admin_user="$2"
  local admin_pass="$3"
  local token_name="$4"
  local cookie_file
  cookie_file="$(mktemp)"
  trap 'rm -f "${cookie_file}"' RETURN

  local attempts=0
  until curl -sf "${admin_url}/healthz" >/dev/null 2>&1; do
    attempts=$((attempts + 1))
    [[ "${attempts}" -le 30 ]] || die "Timed out waiting for Control Plane ${admin_url}/healthz"
    sleep 0.5
  done

  curl -sf -c "${cookie_file}" -H "Content-Type: application/json" \
    -d "{\"username\":\"${admin_user}\",\"password\":\"${admin_pass}\"}" \
    "${admin_url}/api/v1/auth/login" >/dev/null \
    || die "Failed to authenticate to Control Plane at ${admin_url} while minting sync token"

  local resp
  resp="$(curl -sf -b "${cookie_file}" -H "Content-Type: application/json" \
    -d "{\"name\":\"${token_name}\",\"permissions\":[\"releases:sync\"],\"expires_in_days\":0}" \
    "${admin_url}/api/v1/auth/tokens")" \
    || die "Failed to create releases:sync API token"

  local key secret
  key="$(printf '%s' "${resp}" | sed -n 's/.*"api_key":"\([^"]*\)".*/\1/p')"
  secret="$(printf '%s' "${resp}" | sed -n 's/.*"api_secret":"\([^"]*\)".*/\1/p')"
  [[ -n "${key}" && -n "${secret}" ]] || die "Unexpected token response from Control Plane"
  printf '%s\t%s\n' "${key}" "${secret}"
}

install_binaries_for_role() {
  local role="$1"
  local bin_dir="$2"

  if [[ "${role}" == "all" || "${role}" == "control-plane" ]]; then
    [[ -x "${bin_dir}/velda-cp" ]] || die "Missing binary: ${bin_dir}/velda-cp"
    [[ -x "${bin_dir}/velda-container" ]] || die "Missing binary: ${bin_dir}/velda-container"
    install -m 0755 "${bin_dir}/velda-cp" "${INSTALL_BIN_DIR}/velda-cp"
    install -m 0755 "${bin_dir}/velda-container" "${INSTALL_BIN_DIR}/velda-container"
    install -m 0644 "${SCRIPT_DIR}/systemd/velda-cp.service" "${SYSTEMD_DIR}/velda-cp.service"
  fi
  if [[ "${role}" == "all" || "${role}" == "edge" ]]; then
    [[ -x "${bin_dir}/velda-edge" ]] || die "Missing binary: ${bin_dir}/velda-edge"
    [[ -x "${bin_dir}/velda-sync" ]] || die "Missing binary: ${bin_dir}/velda-sync"
    install -m 0755 "${bin_dir}/velda-edge" "${INSTALL_BIN_DIR}/velda-edge"
    install -m 0755 "${bin_dir}/velda-sync" "${INSTALL_BIN_DIR}/velda-sync"
    install -m 0644 "${SCRIPT_DIR}/systemd/velda-edge.service" "${SYSTEMD_DIR}/velda-edge.service"
    install -m 0644 "${SCRIPT_DIR}/systemd/velda-sync.service" "${SYSTEMD_DIR}/velda-sync.service"
  fi
  if [[ "${role}" == "all" ]]; then
    install -m 0644 "${SCRIPT_DIR}/systemd/velda.target" "${SYSTEMD_DIR}/velda.target"
  fi
  systemctl daemon-reload
}

cmd_install() {
  require_root
  require_cmd systemctl
  require_cmd curl

  local role="all"
  local bin_dir="${REPO_ROOT}/target/release"
  local db_url=""
  local admin_user="admin"
  local admin_pass=""
  local cp_endpoint="http://127.0.0.1:8443/api/v1/sync/snapshot"
  local sync_key=""
  local sync_secret=""
  local force_keys=0

  while [[ $# -gt 0 ]]; do
    case "$1" in
      --role) role="$2"; shift 2 ;;
      --bin-dir) bin_dir="$2"; shift 2 ;;
      --db-url) db_url="$2"; shift 2 ;;
      --admin-user) admin_user="$2"; shift 2 ;;
      --admin-pass) admin_pass="$2"; shift 2 ;;
      --cp-endpoint) cp_endpoint="$2"; shift 2 ;;
      --sync-key) sync_key="$2"; shift 2 ;;
      --sync-secret) sync_secret="$2"; shift 2 ;;
      --force-keys) force_keys=1; shift ;;
      *) die "Unknown option for install: $1" ;;
    esac
  done

  case "${role}" in
    all|control-plane|edge) ;;
    *) die "Invalid --role '${role}'. Expected: all, control-plane, or edge." ;;
  esac

  ensure_user_and_dirs "${role}"
  install_binaries_for_role "${role}" "${bin_dir}"

  if [[ "${role}" == "all" || "${role}" == "edge" ]]; then
    apply_sysctl
  fi

  # 1. Key provisioning
  if [[ "${role}" == "all" || "${role}" == "control-plane" ]]; then
    if [[ "${force_keys}" -eq 1 || ! -f "${KEYS_DIR}/cp-local.key" || ! -f "${KEYS_DIR}/dp-seal.pub" ]]; then
      local edge_bin
      edge_bin="$(find_edge_binary "${bin_dir}")"
      log "Generating 3-tier cryptographic keyset in ${KEYS_DIR}..."
      if [[ "${force_keys}" -eq 1 ]]; then
        "${edge_bin}" keygen --out "${KEYS_DIR}" --force
      else
        "${edge_bin}" keygen --out "${KEYS_DIR}"
      fi
    else
      log "Preserving existing keys in ${KEYS_DIR}."
    fi
    chown "${VELDA_USER}:${VELDA_GROUP}" "${KEYS_DIR}/cp-local.key" "${KEYS_DIR}/dp-seal.pub"
    chmod 0400 "${KEYS_DIR}/cp-local.key"
    chmod 0644 "${KEYS_DIR}/dp-seal.pub"
    if [[ -f "${KEYS_DIR}/dp-seal.key" ]]; then
      chown "${VELDA_USER}:${VELDA_GROUP}" "${KEYS_DIR}/dp-seal.key"
      chmod 0400 "${KEYS_DIR}/dp-seal.key"
    fi
    if [[ "${role}" == "control-plane" && -f "${KEYS_DIR}/dp-seal.key" ]]; then
      warn "Dedicated control-plane host should NOT retain ${KEYS_DIR}/dp-seal.key!"
      warn "Transfer ${KEYS_DIR}/dp-seal.key securely to your Edge nodes, then remove it from this Control Plane host."
    fi
  else
    [[ -f "${KEYS_DIR}/dp-seal.key" ]] || die "Edge role requires ${KEYS_DIR}/dp-seal.key (copy from keygen host with mode 0400)."
    chown "${VELDA_USER}:${VELDA_GROUP}" "${KEYS_DIR}/dp-seal.key"
    chmod 0400 "${KEYS_DIR}/dp-seal.key"
  fi

  # 2. Control Plane env & startup
  local generated_pass=0
  if [[ "${role}" == "all" || "${role}" == "control-plane" ]]; then
    if [[ ! -f "${ETC_DIR}/velda-cp.env" ]]; then
      if [[ -z "${admin_pass}" ]]; then
        admin_pass="$(generate_secret_password)"
        generated_pass=1
      fi
      umask 027
      cat > "${ETC_DIR}/velda-cp.env" <<EOF
GIN_MODE=release
VELDA_CP_ADMIN_ADDR=:8080
VELDA_CP_SYNC_ADDR=:8443
VELDA_CP_SQLITE_PATH=${CP_STATE_DIR}/velda-cp.db
${db_url:+VELDA_CP_DATABASE_URL=${db_url}}
VELDA_CP_LOCAL_KEY_FILE=${KEYS_DIR}/cp-local.key
VELDA_DP_SEAL_PUB_FILE=${KEYS_DIR}/dp-seal.pub
VELDA_CP_ADMIN_USER=${admin_user}
VELDA_CP_ADMIN_PASSWORD=${admin_pass}
VELDA_CP_AUDIT_RETENTION_DAYS=30
VELDA_CONTAINER_BIN=${INSTALL_BIN_DIR}/velda-container
EOF
      chown "root:${VELDA_GROUP}" "${ETC_DIR}/velda-cp.env"
      chmod 0640 "${ETC_DIR}/velda-cp.env"
      log "Wrote ${ETC_DIR}/velda-cp.env"
    else
      log "Preserving existing ${ETC_DIR}/velda-cp.env"
    fi

    systemctl enable --now velda-cp.service
    log "Started velda-cp.service"
  fi

  # 3. Edge (velda-edge + velda-sync) env & startup
  if [[ "${role}" == "all" || "${role}" == "edge" ]]; then
    if [[ ! -f "${ETC_DIR}/velda-edge.env" ]]; then
      umask 027
      cat > "${ETC_DIR}/velda-edge.env" <<EOF
VELDA_STORAGE_DIR=${DP_STATE_DIR}
VELDA_SOCKET_PATH=${RUN_DIR}/edge.sock
VELDA_DP_SEAL_KEY_FILE=${KEYS_DIR}/dp-seal.key
RUST_LOG=info
EOF
      chown "root:${VELDA_GROUP}" "${ETC_DIR}/velda-edge.env"
      chmod 0640 "${ETC_DIR}/velda-edge.env"
      log "Wrote ${ETC_DIR}/velda-edge.env"
    else
      log "Preserving existing ${ETC_DIR}/velda-edge.env"
    fi

    if [[ ! -f "${ETC_DIR}/velda-sync.env" ]]; then
      if [[ "${role}" == "all" && ( -z "${sync_key}" || -z "${sync_secret}" ) ]]; then
        if [[ -z "${admin_pass}" ]]; then
          admin_pass="$(sed -n 's/^VELDA_CP_ADMIN_PASSWORD=//p' "${ETC_DIR}/velda-cp.env" | head -n1)"
          admin_user="$(sed -n 's/^VELDA_CP_ADMIN_USER=//p' "${ETC_DIR}/velda-cp.env" | head -n1)"
          admin_user="${admin_user:-admin}"
        fi
        log "Minting least-privilege releases:sync API token for velda-sync..."
        local minted
        minted="$(mint_sync_token "http://127.0.0.1:8080" "${admin_user}" "${admin_pass}" "local-velda-sync")"
        sync_key="${minted%%$'\t'*}"
        sync_secret="${minted#*$'\t'}"
      fi
      [[ -n "${sync_key}" && -n "${sync_secret}" ]] || die "Edge role requires --sync-key and --sync-secret (create a releases:sync token in Control Plane UI)."
      umask 027
      cat > "${ETC_DIR}/velda-sync.env" <<EOF
VELDA_SYNC_MODE=control_plane
VELDA_CONTROL_PLANE_ENDPOINT=${cp_endpoint}
VELDA_SYNC_API_KEY=${sync_key}
VELDA_SYNC_API_SECRET=${sync_secret}
VELDA_STORAGE_DIR=${DP_STATE_DIR}
VELDA_STAGING_DIR=${DP_STATE_DIR}/staging
VELDA_SOCKET_PATH=${RUN_DIR}/edge.sock
VELDA_POLL_INTERVAL_MS=3000
VELDA_CONTROL_PLANE_TIMEOUT_MS=10000
VELDA_SYNC_LOG_LEVEL=info
EOF
      chown "root:${VELDA_GROUP}" "${ETC_DIR}/velda-sync.env"
      chmod 0640 "${ETC_DIR}/velda-sync.env"
      log "Wrote ${ETC_DIR}/velda-sync.env"
    else
      log "Preserving existing ${ETC_DIR}/velda-sync.env"
    fi

    systemctl enable --now velda-edge.service velda-sync.service
    log "Started velda-edge.service and velda-sync.service"
  fi

  if [[ "${role}" == "all" ]]; then
    systemctl enable velda.target >/dev/null 2>&1 || true
  fi

  echo ""
  log "Installation complete (role=${role})."
  if [[ "${generated_pass}" -eq 1 ]]; then
    log "Bootstrap Console Admin -> username: ${admin_user} | password: ${admin_pass}"
    log "Save this password now and enable 2FA after your first sign-in at http://<host>:8080/login."
  fi
}

cmd_upgrade() {
  require_root
  require_cmd systemctl

  local role="all"
  local bin_dir="${REPO_ROOT}/target/release"
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --role) role="$2"; shift 2 ;;
      --bin-dir) bin_dir="$2"; shift 2 ;;
      *) die "Unknown option for upgrade: $1" ;;
    esac
  done

  local units=()
  [[ "${role}" == "all" || "${role}" == "edge" ]] && units+=(velda-edge.service velda-sync.service)
  [[ "${role}" == "all" || "${role}" == "control-plane" ]] && units+=(velda-cp.service)

  log "Stopping services for atomic binary swap: ${units[*]}"
  systemctl stop "${units[@]}" || true
  install_binaries_for_role "${role}" "${bin_dir}"

  if [[ "${role}" == "all" || "${role}" == "control-plane" ]]; then
    systemctl start velda-cp.service
    sleep 1
  fi
  if [[ "${role}" == "all" || "${role}" == "edge" ]]; then
    systemctl start velda-sync.service
    sleep 1
    systemctl start velda-edge.service
  fi
  sleep 1
  cmd_status
}

cmd_status() {
  for svc in velda-cp.service velda-sync.service velda-edge.service; do
    if systemctl list-unit-files "${svc}" --no-legend 2>/dev/null | grep -q "${svc}"; then
      printf '  %-20s %s\n' "${svc}" "$(systemctl is-active "${svc}" 2>/dev/null || true)"
    fi
  done
  if [[ -d "${KEYS_DIR}" ]]; then
    echo "Keys (${KEYS_DIR}):"
    ls -la "${KEYS_DIR}"
  fi
  if curl -sf http://127.0.0.1:8080/healthz >/dev/null 2>&1; then
    log "Control Plane /healthz: OK"
  fi
}

cmd_backup() {
  require_root
  require_cmd tar
  require_cmd sha256sum

  local out_dir=""
  local encrypt=0
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --out|-o) out_dir="$2"; shift 2 ;;
      --encrypt) encrypt=1; shift ;;
      *) die "Unknown option for backup: $1" ;;
    esac
  done
  [[ -n "${out_dir}" ]] || die "backup requires --out <dir>"
  mkdir -p "${out_dir}"

  local ts stage_dir archive_name archive_path
  ts="$(date -u +%Y%m%dT%H%M%SZ)"
  stage_dir="$(mktemp -d)"
  trap 'rm -rf "${stage_dir}"' EXIT

  mkdir -p "${stage_dir}/db" "${stage_dir}/etc" "${stage_dir}/lkg"

  # 1. Database backup (includes all configs, releases, IAM, and container_artifacts zstd .wasm blobs)
  local db_url="" sqlite_path="${CP_STATE_DIR}/velda-cp.db"
  if [[ -f "${ETC_DIR}/velda-cp.env" ]]; then
    db_url="$(sed -n 's/^VELDA_CP_DATABASE_URL=//p' "${ETC_DIR}/velda-cp.env" | head -n1)"
    local cfg_sqlite
    cfg_sqlite="$(sed -n 's/^VELDA_CP_SQLITE_PATH=//p' "${ETC_DIR}/velda-cp.env" | head -n1)"
    [[ -n "${cfg_sqlite}" ]] && sqlite_path="${cfg_sqlite}"
  fi

  local db_kind="none"
  if [[ -n "${db_url}" ]]; then
    require_cmd pg_dump
    db_kind="postgres"
    log "Dumping PostgreSQL database (custom format)..."
    pg_dump --format=custom --no-owner --no-acl --file="${stage_dir}/db/velda-cp.pgdump" "${db_url}"
  elif [[ -f "${sqlite_path}" ]]; then
    db_kind="sqlite"
    if command -v sqlite3 >/dev/null 2>&1; then
      log "Snapshotting SQLite database via online .backup..."
      sqlite3 "${sqlite_path}" ".backup '${stage_dir}/db/velda-cp.db'"
    else
      warn "sqlite3 CLI not found; falling back to WAL-consistent file copy (briefly pause writes if possible)."
      cp -a "${sqlite_path}" "${stage_dir}/db/velda-cp.db"
      [[ -f "${sqlite_path}-wal" ]] && cp -a "${sqlite_path}-wal" "${stage_dir}/db/velda-cp.db-wal"
      [[ -f "${sqlite_path}-shm" ]] && cp -a "${sqlite_path}-shm" "${stage_dir}/db/velda-cp.db-shm"
    fi
  fi

  # 2. 3-tier keys, certs, and env files
  [[ -d "${KEYS_DIR}" ]] && cp -a "${KEYS_DIR}" "${stage_dir}/etc/keys"
  [[ -d "${ETC_DIR}/certs" ]] && cp -a "${ETC_DIR}/certs" "${stage_dir}/etc/certs"
  for f in "${ETC_DIR}"/*.env; do
    [[ -f "$f" ]] && cp -a "$f" "${stage_dir}/etc/"
  done

  # 3. LKG compiled artifacts & cached .wasm blobs (for fast cold DR)
  if [[ -d "${DP_STATE_DIR}/artifacts" ]]; then
    cp -a "${DP_STATE_DIR}/artifacts" "${stage_dir}/lkg/artifacts"
  fi
  for binf in "${DP_STATE_DIR}"/*.bin "${DP_STATE_DIR}/manifest.json"; do
    [[ -f "${binf}" ]] && cp -a "${binf}" "${stage_dir}/lkg/"
  done

  cat > "${stage_dir}/manifest.txt" <<EOF
velda_backup_version=1
timestamp_utc=${ts}
hostname=$(hostname -f 2>/dev/null || hostname)
db_kind=${db_kind}
EOF

  (cd "${stage_dir}" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS)

  archive_name="velda-backup-${ts}.tar.gz"
  archive_path="${out_dir}/${archive_name}"
  umask 077
  tar -C "${stage_dir}" -czf "${archive_path}" .

  if [[ "${encrypt}" -eq 1 ]]; then
    require_cmd openssl
    local enc_path="${archive_path}.enc"
    if [[ -n "${VELDA_BACKUP_PASSPHRASE:-}" ]]; then
      openssl enc -aes-256-cbc -pbkdf2 -iter 200000 -salt -in "${archive_path}" -out "${enc_path}" -pass env:VELDA_BACKUP_PASSPHRASE
    else
      openssl enc -aes-256-cbc -pbkdf2 -iter 200000 -salt -in "${archive_path}" -out "${enc_path}"
    fi
    rm -f "${archive_path}"
    chmod 0600 "${enc_path}"
    log "Encrypted backup created: ${enc_path}"
  else
    chmod 0600 "${archive_path}"
    warn "Backup contains private keys (cp-local.key / dp-seal.key). Store securely or pass --encrypt."
    log "Backup created: ${archive_path}"
  fi
}

cmd_restore() {
  require_root
  require_cmd tar
  require_cmd sha256sum

  local archive=""
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --archive|-a) archive="$2"; shift 2 ;;
      *) die "Unknown option for restore: $1" ;;
    esac
  done
  [[ -n "${archive}" && -f "${archive}" ]] || die "restore requires an existing --archive <path>"

  local stage_dir tar_input
  stage_dir="$(mktemp -d)"
  trap 'rm -rf "${stage_dir}"' EXIT

  tar_input="${archive}"
  if [[ "${archive}" == *.enc ]]; then
    require_cmd openssl
    tar_input="${stage_dir}/decrypted.tar.gz"
    log "Decrypting backup archive..."
    if [[ -n "${VELDA_BACKUP_PASSPHRASE:-}" ]]; then
      openssl enc -d -aes-256-cbc -pbkdf2 -iter 200000 -in "${archive}" -out "${tar_input}" -pass env:VELDA_BACKUP_PASSPHRASE
    else
      openssl enc -d -aes-256-cbc -pbkdf2 -iter 200000 -in "${archive}" -out "${tar_input}"
    fi
  fi

  mkdir -p "${stage_dir}/extracted"
  tar -C "${stage_dir}/extracted" -xzf "${tar_input}"

  log "Verifying SHA256SUMS manifest..."
  (cd "${stage_dir}/extracted" && sha256sum -c SHA256SUMS >/dev/null) || die "Backup integrity check failed!"

  log "Stopping Velda services before restore..."
  systemctl stop velda-edge.service velda-sync.service velda-cp.service 2>/dev/null || true

  ensure_user_and_dirs "all"

  # Restore keys, certs, env
  if [[ -d "${stage_dir}/extracted/etc/keys" ]]; then
    cp -a "${stage_dir}/extracted/etc/keys/." "${KEYS_DIR}/"
    [[ -f "${KEYS_DIR}/cp-local.key" ]] && chown "${VELDA_USER}:${VELDA_GROUP}" "${KEYS_DIR}/cp-local.key" && chmod 0400 "${KEYS_DIR}/cp-local.key"
    [[ -f "${KEYS_DIR}/dp-seal.key" ]]  && chown "${VELDA_USER}:${VELDA_GROUP}" "${KEYS_DIR}/dp-seal.key"  && chmod 0400 "${KEYS_DIR}/dp-seal.key"
    [[ -f "${KEYS_DIR}/dp-seal.pub" ]]  && chown "${VELDA_USER}:${VELDA_GROUP}" "${KEYS_DIR}/dp-seal.pub"  && chmod 0644 "${KEYS_DIR}/dp-seal.pub"
  fi
  if [[ -d "${stage_dir}/extracted/etc/certs" ]]; then
    install -d -m 0750 -o root -g "${VELDA_GROUP}" "${ETC_DIR}/certs"
    cp -a "${stage_dir}/extracted/etc/certs/." "${ETC_DIR}/certs/"
  fi
  for f in "${stage_dir}/extracted/etc"/*.env; do
    if [[ -f "$f" ]]; then
      install -m 0640 -o root -g "${VELDA_GROUP}" "$f" "${ETC_DIR}/$(basename "$f")"
    fi
  done

  # Restore DB
  local db_kind
  db_kind="$(sed -n 's/^db_kind=//p' "${stage_dir}/extracted/manifest.txt" | head -n1)"
  if [[ "${db_kind}" == "postgres" ]]; then
    require_cmd pg_restore
    local db_url
    db_url="$(sed -n 's/^VELDA_CP_DATABASE_URL=//p' "${ETC_DIR}/velda-cp.env" | head -n1)"
    [[ -n "${db_url}" ]] || die "VELDA_CP_DATABASE_URL missing in restored velda-cp.env"
    log "Restoring PostgreSQL database..."
    pg_restore --clean --if-exists --no-owner --no-acl --dbname="${db_url}" "${stage_dir}/extracted/db/velda-cp.pgdump"
  elif [[ "${db_kind}" == "sqlite" ]]; then
    local sqlite_path="${CP_STATE_DIR}/velda-cp.db"
    local cfg_sqlite
    cfg_sqlite="$(sed -n 's/^VELDA_CP_SQLITE_PATH=//p' "${ETC_DIR}/velda-cp.env" | head -n1)"
    [[ -n "${cfg_sqlite}" ]] && sqlite_path="${cfg_sqlite}"
    rm -f "${sqlite_path}" "${sqlite_path}-wal" "${sqlite_path}-shm"
    install -m 0640 -o "${VELDA_USER}" -g "${VELDA_GROUP}" "${stage_dir}/extracted/db/velda-cp.db" "${sqlite_path}"
    log "Restored SQLite database to ${sqlite_path}"
  fi

  # Restore LKG cache if present
  if [[ -d "${stage_dir}/extracted/lkg" ]]; then
    cp -a "${stage_dir}/extracted/lkg/." "${DP_STATE_DIR}/"
    chown -R "${VELDA_USER}:${VELDA_GROUP}" "${DP_STATE_DIR}"
  fi

  log "Restarting installed Velda services..."
  for svc in velda-cp.service velda-sync.service velda-edge.service; do
    if systemctl list-unit-files "${svc}" --no-legend 2>/dev/null | grep -q "${svc}"; then
      systemctl start "${svc}"
      sleep 1
    fi
  done
  cmd_status
  log "Restore complete."
}

main() {
  local cmd="${1:-}"
  shift || true
  case "${cmd}" in
    build)   cmd_build "$@" ;;
    keygen)  cmd_keygen "$@" ;;
    install) cmd_install "$@" ;;
    upgrade) cmd_upgrade "$@" ;;
    status)  cmd_status "$@" ;;
    backup)  cmd_backup "$@" ;;
    restore) cmd_restore "$@" ;;
    -h|--help|"") usage ;;
    *) die "Unknown command: ${cmd}. Run '$0 --help'." ;;
  esac
}

main "$@"
