#!/busybox/sh
set -eu

case "${1:-}" in
  init-keygen)
    mkdir -p /keys/cp /keys/dp /run/velda /var/lib/velda/staging /var/lib/velda-cp /sync-auth
    if [ ! -f /keys/cp/cp-local.key ] || [ ! -f /keys/cp/dp-seal.pub ] || [ ! -f /keys/dp/dp-seal.key ]; then
      tmp="$(mktemp -d)"
      /usr/local/bin/velda-edge keygen --out "${tmp}"
      install -m 0400 -o 65532 -g 65532 "${tmp}/cp-local.key" /keys/cp/cp-local.key
      install -m 0644 -o 65532 -g 65532 "${tmp}/dp-seal.pub"  /keys/cp/dp-seal.pub
      install -m 0400 -o 65532 -g 65532 "${tmp}/dp-seal.key"  /keys/dp/dp-seal.key
      rm -rf "${tmp}"
      echo "[velda-init] Generated 3-tier cryptographic keyset (cp-local.key, dp-seal.pub, dp-seal.key)."
    else
      echo "[velda-init] Existing 3-tier keyset detected; preserving keys."
    fi
    chown -R 65532:65532 /run/velda /var/lib/velda /var/lib/velda-cp /sync-auth
    exit 0
    ;;
  init-sync)
    if [ -s /sync-auth/sync.env ]; then
      echo "[velda-init] Existing sync credentials found; skipping token mint."
      exit 0
    fi
    cp_url="${VELDA_CP_ADMIN_URL:-http://velda-cp:8080}"
    admin_user="${VELDA_CP_ADMIN_USER:-admin}"
    admin_pass="${VELDA_CP_ADMIN_PASSWORD:?Set VELDA_CP_ADMIN_PASSWORD}"
    hdrs="$(mktemp)"
    trap 'rm -f "${hdrs}"' EXIT
    wget -q -S -T 10 \
      --header="Content-Type: application/json" \
      --post-data="{\"username\":\"${admin_user}\",\"password\":\"${admin_pass}\"}" \
      -O /dev/null "${cp_url}/api/v1/auth/login" 2>"${hdrs}"
    cookie="$(sed -n 's/^[[:space:]]*[Ss]et-[Cc]ookie:[[:space:]]*\([^;]*\).*/\1/p' "${hdrs}" | head -n 1)"
    if [ -z "${cookie}" ]; then
      echo "[velda-init] Failed to authenticate admin user against ${cp_url}" >&2
      exit 1
    fi
    resp="$(wget -q -T 10 \
      --header="Content-Type: application/json" \
      --header="Cookie: ${cookie}" \
      --post-data='{"name":"docker-velda-sync","permissions":["releases:sync"],"expires_in_days":0}' \
      -O - "${cp_url}/api/v1/auth/tokens")"
    key="$(printf '%s' "${resp}" | sed -n 's/.*"api_key":"\([^"]*\)".*/\1/p')"
    sec="$(printf '%s' "${resp}" | sed -n 's/.*"api_secret":"\([^"]*\)".*/\1/p')"
    if [ -z "${key}" ] || [ -z "${sec}" ]; then
      echo "[velda-init] Failed to mint releases:sync token" >&2
      exit 1
    fi
    umask 077
    tmp="$(mktemp /sync-auth/.sync.env.XXXXXX)"
    printf 'export VELDA_SYNC_API_KEY=%s\nexport VELDA_SYNC_API_SECRET=%s\n' "${key}" "${sec}" > "${tmp}"
    chmod 0600 "${tmp}"
    mv "${tmp}" /sync-auth/sync.env
    echo "[velda-init] Minted least-privilege releases:sync token."
    exit 0
    ;;
esac

if [ "$#" -gt 0 ] || [ -z "${VELDA_CONTROL_PLANE_ENDPOINT:-}" ]; then
  exec /usr/local/bin/velda-edge "$@"
fi

export VELDA_SYNC_MODE="${VELDA_SYNC_MODE:-control_plane}"

if [ -n "${VELDA_SYNC_ENV_FILE:-}" ] && [ -s "${VELDA_SYNC_ENV_FILE}" ]; then
  # shellcheck disable=SC1090
  . "${VELDA_SYNC_ENV_FILE}"
fi

/usr/local/bin/velda-edge &
EDGE_PID=$!

/usr/local/bin/velda-sync &
SYNC_PID=$!

shutdown() {
  kill -TERM "${SYNC_PID}" "${EDGE_PID}" 2>/dev/null || true
}
trap shutdown INT TERM

set +e
wait "${EDGE_PID}"
EDGE_STATUS=$?
kill -TERM "${SYNC_PID}" 2>/dev/null || true
wait "${SYNC_PID}" 2>/dev/null || true
exit "${EDGE_STATUS}"
