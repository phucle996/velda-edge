#!/bin/sh
set -e
if [ "$1" = "remove" ] || [ "$1" = "0" ]; then
  if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
    systemctl stop velda-cp.service 2>/dev/null || true
    systemctl disable velda-cp.service 2>/dev/null || true
  fi
fi
