#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Easy one-line installer:
#   curl -fsSL https://raw.githubusercontent.com/maxy618/clevo-control-center/main/install.sh | sudo bash
#
# Downloads the latest release archive and runs its installer. When executed
# from a local checkout (./install.sh) it uses the local files instead.
set -euo pipefail

if [ "$(id -u)" -ne 0 ]; then
  echo "Run this installer as root, e.g.:" >&2
  echo "  curl -fsSL https://raw.githubusercontent.com/maxy618/clevo-control-center/main/install.sh | sudo bash" >&2
  exit 1
fi

SELF_DIR=""
if [ -n "${BASH_SOURCE[0]:-}" ] && [ -f "${BASH_SOURCE[0]}" ]; then
  SELF_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
fi
if [ -n "$SELF_DIR" ] && [ -f "$SELF_DIR/scripts/install.sh" ] && [ -d "$SELF_DIR/driver" ]; then
  exec bash "$SELF_DIR/scripts/install.sh" "$@"
fi

RELEASE_URL="${CLEVO_CC_TARBALL_URL:-https://github.com/maxy618/clevo-control-center/releases/latest/download/clevo-control-center-linux-x86_64.tar.gz}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "==> Downloading Clevo Control Center service…"
if command -v curl >/dev/null 2>&1; then
  curl -fsSL "$RELEASE_URL" -o "$TMP/clevo-cc.tar.gz"
elif command -v wget >/dev/null 2>&1; then
  wget -qO "$TMP/clevo-cc.tar.gz" "$RELEASE_URL"
else
  echo "error: curl or wget is required to download the release archive" >&2
  exit 1
fi

tar -xzf "$TMP/clevo-cc.tar.gz" -C "$TMP"
INSTALLER="$(find "$TMP" -maxdepth 3 -type f -path '*/scripts/install.sh' | head -n1)"
if [ -z "$INSTALLER" ]; then
  echo "error: scripts/install.sh not found in the downloaded archive" >&2
  exit 1
fi
exec bash "$INSTALLER" "$@"
