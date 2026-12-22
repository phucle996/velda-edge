#!/bin/sh
set -e
if ! getent group velda >/dev/null 2>&1; then
  groupadd --system velda
fi
if ! id -u velda >/dev/null 2>&1; then
  useradd --system --gid velda --home-dir /var/lib/velda --no-create-home --shell /usr/sbin/nologin velda
fi
install -d -m 0750 -o velda -g velda /var/lib/velda /var/lib/velda/staging /run/velda
install -d -m 0750 -o root -g velda /etc/velda /etc/velda/keys /etc/velda/certs
if [ ! -f /etc/velda/velda-edge.env ]; then
  install -m 0640 -o root -g velda /etc/velda/velda-edge.env.example /etc/velda/velda-edge.env
fi
if [ ! -f /etc/velda/velda-sync.env ]; then
  install -m 0640 -o root -g velda /etc/velda/velda-sync.env.example /etc/velda/velda-sync.env
fi
if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
  systemctl daemon-reload || true
fi
echo "Velda Edge installed. Configure /etc/velda/velda-edge.env and /etc/velda/velda-sync.env, then run:"
echo "  sudo systemctl enable --now velda-edge velda-sync"
