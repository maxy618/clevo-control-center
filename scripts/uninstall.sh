#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Removes the Clevo Control Center service, daemon, CLI, DKMS driver and
# integration files. Pass --purge to also remove /var/lib/clevo-cc.
set -uo pipefail

PURGE=0
for arg in "$@"; do
  case "$arg" in
    --purge) PURGE=1 ;;
    -h|--help)
      echo "Usage: sudo $0 [--purge]"
      exit 0
      ;;
    *) echo "Unknown option: $arg" >&2; exit 2 ;;
  esac
done

if [ "$(id -u)" -ne 0 ]; then
  echo "Please run the uninstaller as root: sudo $0 [--purge]" >&2
  exit 1
fi

say() { printf '==> %s\n' "$*"; }

if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
  say "Stopping and disabling clevo-ccd.service"
  systemctl disable --now clevo-ccd.service >/dev/null 2>&1 || true
fi

say "Removing DKMS modules"
if command -v dkms >/dev/null 2>&1; then
  shopt -s nullglob
  for dir in /usr/src/clevo-cc-*; do
    ver="${dir#/usr/src/clevo-cc-}"
    dkms remove -m clevo-cc -v "$ver" --all >/dev/null 2>&1 || true
    rm -rf "$dir"
  done
  shopt -u nullglob
fi

for mod in clevo_cc_acpi clevo_cc_wmi clevo_cc_uniwill clevo_cc_core; do
  modprobe -r "$mod" >/dev/null 2>&1 || true
done
if command -v depmod >/dev/null 2>&1; then
  depmod -a >/dev/null 2>&1 || true
fi

say "Removing service and application files"
rm -rf /usr/libexec/clevo-cc /opt/clevo-control-center
rm -f /usr/bin/clevo-cc-cli /usr/bin/clevo-cc
rm -f /etc/systemd/system/clevo-ccd.service
rm -f /etc/modules-load.d/clevo-cc.conf
rm -f /etc/dbus-1/system.d/org.clevocc.ControlCenter.conf
rm -f /usr/share/dbus-1/system-services/org.clevocc.ControlCenter.service
rm -f /usr/share/applications/clevo-control-center.desktop
rm -f /usr/share/icons/hicolor/scalable/apps/clevo-control-center.svg
rm -f /usr/share/icons/hicolor/512x512/apps/clevo-control-center.png

if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
  systemctl daemon-reload
  systemctl reload dbus-broker.service >/dev/null 2>&1 || systemctl reload dbus.service >/dev/null 2>&1 || true
fi

if [ "$PURGE" -eq 1 ]; then
  say "Removing saved settings (/var/lib/clevo-cc)"
  rm -rf /var/lib/clevo-cc
else
  if [ -d /var/lib/clevo-cc ]; then
    say "Kept /var/lib/clevo-cc (settings). Use --purge to remove it."
  fi
fi

say "Clevo Control Center service was uninstalled."
