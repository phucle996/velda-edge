#!/usr/bin/env bash
set -euo pipefail
umask 022

# Package Velda Edge or Velda Control Plane into both Debian (.deb) and RPM (.rpm) archives via nFPM.
# Usage:
#   ./deploy/packaging/build-packages.sh edge <version> <edition> <bin_dir> <out_dir>
#   ./deploy/packaging/build-packages.sh control-plane <version> <edition> <cp_bin> <container_bin> <out_dir>

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SCRIPTS_DIR="${REPO_ROOT}/deploy/packaging/scripts"
ROLE="${1:?role must be 'edge' or 'control-plane'}"
RAW_VER="${2:?version required (e.g. 0.1.0)}"
EDITION="${3:?edition required (e.g. amd64-v2, amd64-v3, amd64-v4, arm64)}"

VER="${RAW_VER#v}"
case "${EDITION}" in
  amd64|amd64-v2) NFPM_ARCH="amd64"; RPM_SUFFIX="x86_64-v2" ;;
  amd64-v3)       NFPM_ARCH="amd64"; RPM_SUFFIX="x86_64-v3" ;;
  amd64-v4)       NFPM_ARCH="amd64"; RPM_SUFFIX="x86_64-v4" ;;
  arm64)          NFPM_ARCH="arm64"; RPM_SUFFIX="aarch64" ;;
  *) echo "Unsupported edition: ${EDITION}" >&2; exit 1 ;;
esac

command -v nfpm >/dev/null 2>&1 || { echo "nfpm not found in PATH" >&2; exit 1; }

CFG="$(mktemp --suffix=.yaml)"
trap 'rm -f "${CFG}"' EXIT

case "${ROLE}" in
  edge)
    BIN_DIR="$(cd "${4:?bin_dir required}" && pwd)"
    OUT_DIR="${5:?out_dir required}"
    mkdir -p "${OUT_DIR}"
    PKG_NAME="velda-edge"
    DEB_OUT="${OUT_DIR}/${PKG_NAME}_${VER}_${EDITION}.deb"
    RPM_OUT="${OUT_DIR}/${PKG_NAME}-${VER}-1.${RPM_SUFFIX}.rpm"

    cat > "${CFG}" <<EOF
name: ${PKG_NAME}
arch: ${NFPM_ARCH}
platform: linux
version: "${VER}"
release: "1"
section: net
priority: optional
maintainer: "Velda Edge Contributors <maintainers@velda.dev>"
description: |
  Velda Edge high-performance L4/L7 data plane and sync daemon (${EDITION})
  Autonomous Rust edge proxy supporting HTTP/1.1, HTTP/2, HTTP/3, gRPC,
  Raw TCP/UDP, ETP connectors, Wasm edge containers, and OpenAI-compatible AI Gateway.
homepage: "https://github.com/phucle996/velda-edge"
license: "Apache-2.0"
depends:
  - ca-certificates
contents:
  - src: ${BIN_DIR}/velda-edge
    dst: /usr/local/bin/velda-edge
    file_info:
      mode: 0755
  - src: ${BIN_DIR}/velda-sync
    dst: /usr/local/bin/velda-sync
    file_info:
      mode: 0755
  - src: ${REPO_ROOT}/deploy/systemd/velda-edge.service
    dst: /usr/lib/systemd/system/velda-edge.service
    file_info:
      mode: 0644
  - src: ${REPO_ROOT}/deploy/systemd/velda-sync.service
    dst: /usr/lib/systemd/system/velda-sync.service
    file_info:
      mode: 0644
  - src: ${REPO_ROOT}/99-velda.conf
    dst: /etc/sysctl.d/99-velda.conf
    type: config|noreplace
    file_info:
      mode: 0644
  - src: ${REPO_ROOT}/deploy/env/velda-edge.env.example
    dst: /etc/velda/velda-edge.env.example
    file_info:
      mode: 0644
  - src: ${REPO_ROOT}/deploy/env/velda-sync.env.example
    dst: /etc/velda/velda-sync.env.example
    file_info:
      mode: 0644
scripts:
  postinstall: ${SCRIPTS_DIR}/edge-postinst.sh
  preremove: ${SCRIPTS_DIR}/edge-prerm.sh
  postremove: ${SCRIPTS_DIR}/common-postrm.sh
EOF
    ;;

  control-plane)
    CP_BIN="$(realpath "${4:?cp_bin required}")"
    CTR_BIN="$(realpath "${5:?container_bin required}")"
    OUT_DIR="${6:?out_dir required}"
    mkdir -p "${OUT_DIR}"
    PKG_NAME="velda-control-plane"
    DEB_OUT="${OUT_DIR}/${PKG_NAME}_${VER}_${EDITION}.deb"
    RPM_OUT="${OUT_DIR}/${PKG_NAME}-${VER}-1.${RPM_SUFFIX}.rpm"

    cat > "${CFG}" <<EOF
name: ${PKG_NAME}
arch: ${NFPM_ARCH}
platform: linux
version: "${VER}"
release: "1"
section: net
priority: optional
maintainer: "Velda Edge Contributors <maintainers@velda.dev>"
description: |
  Velda Edge Control Plane with embedded Web Console and Wasm CLI (${EDITION})
  Stateless Go Control Plane with embedded React Console, SQLite/PostgreSQL storage,
  GitOps ChangeOps, team RBAC, and zero-trust vseal:v1 secret sealing.
homepage: "https://github.com/phucle996/velda-edge"
license: "Apache-2.0"
depends:
  - ca-certificates
contents:
  - src: ${CP_BIN}
    dst: /usr/local/bin/velda-cp
    file_info:
      mode: 0755
  - src: ${CTR_BIN}
    dst: /usr/local/bin/velda-container
    file_info:
      mode: 0755
  - src: ${REPO_ROOT}/deploy/systemd/velda-cp.service
    dst: /usr/lib/systemd/system/velda-cp.service
    file_info:
      mode: 0644
  - src: ${REPO_ROOT}/deploy/env/velda-cp.env.example
    dst: /etc/velda/velda-cp.env.example
    file_info:
      mode: 0644
scripts:
  postinstall: ${SCRIPTS_DIR}/cp-postinst.sh
  preremove: ${SCRIPTS_DIR}/cp-prerm.sh
  postremove: ${SCRIPTS_DIR}/common-postrm.sh
EOF
    ;;

  *)
    echo "Unknown role: ${ROLE} (expected 'edge' or 'control-plane')" >&2
    exit 1
    ;;
esac

nfpm package --config "${CFG}" --packager deb --target "${DEB_OUT}"
nfpm package --config "${CFG}" --packager rpm --target "${RPM_OUT}"
echo "Built ${DEB_OUT} and ${RPM_OUT}"
