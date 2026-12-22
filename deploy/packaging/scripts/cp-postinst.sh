#!/bin/sh
set -e
if ! getent group velda >/dev/null 2>&1; then
  groupadd --system velda
fi
if ! id -u velda >/dev/null 2>&1; then
  useradd --system --gid velda --home-dir /var/lib/velda-cp --no-create-home --shell /usr/sbin/nologin velda
fi
install -d -m 0750 -o velda -g velda /var/lib/velda-cp
install -d -m 0750 -o root -g velda /etc/velda /etc/velda/keys /etc/velda/certs
if [ ! -f /etc/velda/velda-cp.env ]; then
  install -m 0640 -o root -g velda /etc/velda/velda-cp.env.example /etc/velda/velda-cp.env
fi
if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
  systemctl daemon-reload || true
fi
echo "Velda Control Plane installed. Configure /etc/velda/velda-cp.env and keys in /etc/velda/keys, then run:"
echo "  sudo systemctl enable --now velda-cp"
