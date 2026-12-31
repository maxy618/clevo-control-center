#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Clevo Control Center service installer (always-on keyboard backlight daemon).
#
# Installs:
#   - clevo-cc DKMS kernel modules (Clevo ACPI/WMI + Uniwill WMI)
#   - clevo-ccd daemon + clevo-cc-cli (Rust, static binaries)
#   - systemd service, D-Bus activation, modules-load.d autoload
#   - default config: cyan at full brightness, hotkeys + restore on boot/sleep
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [ -f "$SCRIPT_DIR/driver/dkms.conf" ]; then
  ROOT_DIR="$SCRIPT_DIR"
else
  ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
fi

BOLD=$'\033[1m'; RED=$'\033[31m'; GREEN=$'\033[32m'; YELLOW=$'\033[33m'; CYAN=$'\033[36m'; RESET=$'\033[0m'
if [ ! -t 1 ]; then BOLD=""; RED=""; GREEN=""; YELLOW=""; CYAN=""; RESET=""; fi
info() { printf '%s==>%s %s\n' "$CYAN" "$RESET" "$*"; }
ok() { printf '%s  ✓%s %s\n' "$GREEN" "$RESET" "$*"; }
warn() { printf '%s  !%s %s\n' "$YELLOW" "$RESET" "$*" >&2; }
die() { printf '%serror:%s %s\n' "$RED" "$RESET" "$*" >&2; exit 1; }

[ "$(id -u)" -eq 0 ] || die "Please run the installer as root: sudo $0"
[ "$(uname -s)" = "Linux" ] || die "This installer only supports Linux."
[ "$(uname -m)" = "x86_64" ] || die "Prebuilt binaries are provided for x86_64 only (found $(uname -m))."

find_first() {
  local f
  for f in "$@"; do
    if [ -f "$f" ]; then printf '%s' "$f"; return 0; fi
  done
  return 1
}

DRIVER_DIR="$ROOT_DIR/driver"
[ -f "$DRIVER_DIR/dkms.conf" ] || die "Driver sources not found in $DRIVER_DIR."
VERSION="$(sed -n 's/^PACKAGE_VERSION="\(.*\)"/\1/p' "$DRIVER_DIR/dkms.conf" | head -n1)"
[ -n "$VERSION" ] || die "Could not determine version from driver/dkms.conf"

DAEMON_BIN="$(find_first "$ROOT_DIR/bin/clevo-ccd" "$ROOT_DIR/backend/target/x86_64-unknown-linux-musl/release/clevo-ccd" "$ROOT_DIR/backend/target/release/clevo-ccd")" || die "clevo-ccd binary not found."
CLI_BIN="$(find_first "$ROOT_DIR/bin/clevo-cc-cli" "$ROOT_DIR/backend/target/x86_64-unknown-linux-musl/release/clevo-cc-cli" "$ROOT_DIR/backend/target/release/clevo-cc-cli")" || die "clevo-cc-cli binary not found."

for required in \
  "$ROOT_DIR/packaging/systemd/clevo-ccd.service" \
  "$ROOT_DIR/packaging/dbus/org.clevocc.ControlCenter.conf" \
  "$ROOT_DIR/packaging/dbus/org.clevocc.ControlCenter.service"; do
  [ -f "$required" ] || die "Missing packaging file: $required"
done

info "Clevo Control Center service ${BOLD}$VERSION${RESET} installer"
info "Payload: $ROOT_DIR"

# ---------- Build dependencies --------------------------------------------
PM=""
for candidate in apt-get dnf pacman zypper; do
  if command -v "$candidate" >/dev/null 2>&1; then PM="$candidate"; break; fi
done

need_build_deps() {
  command -v dkms >/dev/null 2>&1 || return 0
  command -v gcc >/dev/null 2>&1 || return 0
  command -v make >/dev/null 2>&1 || return 0
  [ -d "/lib/modules/$(uname -r)/build" ] || return 0
  return 1
}

install_build_deps() {
  need_build_deps || return 0
  info "Installing build dependencies (DKMS, compiler, kernel headers for $(uname -r))…"
  case "$PM" in
    apt-get)
      export DEBIAN_FRONTEND=noninteractive
      apt-get update -qq || warn "apt-get update reported errors; continuing"
      apt-get install -y dkms build-essential "linux-headers-$(uname -r)" \
        || apt-get install -y dkms build-essential linux-headers-generic \
        || die "Could not install DKMS/kernel headers. Install dkms, build-essential and linux-headers-$(uname -r), then re-run."
      ;;
    dnf)
      dnf install -y dkms gcc make "kernel-devel-$(uname -r)" kernel-headers \
        || dnf install -y dkms gcc make kernel-devel kernel-headers \
        || die "Could not install DKMS/kernel headers. Install dkms, gcc, make and kernel-devel, then re-run."
      ;;
    pacman)
      local krel hdr
      krel="$(uname -r)"
      case "$krel" in
        *-lts) hdr="linux-lts-headers" ;;
        *-zen) hdr="linux-zen-headers" ;;
        *-hardened) hdr="linux-hardened-headers" ;;
        *-rt) hdr="linux-rt-headers" ;;
        *) hdr="linux-headers" ;;
      esac
      pacman -Sy --noconfirm --needed dkms base-devel "$hdr" \
        || die "Could not install DKMS/base-devel/$hdr."
      ;;
    zypper)
      zypper --non-interactive --gpg-auto-import-keys refresh >/dev/null 2>&1 || true
      zypper --non-interactive install dkms gcc make kernel-devel kernel-default-devel \
        || die "Could not install DKMS/kernel headers."
      ;;
    *)
      die "Unsupported package manager. Install dkms, gcc, make and kernel headers for $(uname -r), then re-run."
      ;;
  esac
  [ -d "/lib/modules/$(uname -r)/build" ] || die "Kernel headers for $(uname -r) are still missing. Boot the newest installed kernel or install its headers, then re-run."
  ok "Build dependencies ready"
}

install_build_deps
command -v dkms >/dev/null 2>&1 || die "dkms is not available."

# ---------- DKMS kernel driver --------------------------------------------
info "Installing clevo-cc kernel modules with DKMS (version $VERSION)…"
while IFS= read -r old_version; do
  [ -n "$old_version" ] || continue
  [ "$old_version" = "$VERSION" ] && continue
  info "Removing previous clevo-cc $old_version DKMS installation…"
  dkms remove -m clevo-cc -v "$old_version" --all >/dev/null 2>&1 || true
  rm -rf "/usr/src/clevo-cc-$old_version"
done < <(dkms status 2>/dev/null | sed -n 's/^clevo-cc\/\([^,]*\),.*/\1/p' | sort -u)

DKMS_SRC="/usr/src/clevo-cc-$VERSION"
if dkms status -m clevo-cc -v "$VERSION" 2>/dev/null | grep "clevo-cc" >/dev/null 2>&1; then
  dkms remove -m clevo-cc -v "$VERSION" --all >/dev/null 2>&1 || true
fi
rm -rf "$DKMS_SRC"
mkdir -p "$DKMS_SRC"
cp -a "$DRIVER_DIR/." "$DKMS_SRC/"
find "$DKMS_SRC" -maxdepth 1 -type f \( -name '*.ko' -o -name '*.o' -o -name '*.mod' -o -name '*.mod.c' -o -name 'Module.symvers' -o -name 'modules.order' -o -name 'Module.markers' -o -name '.*.cmd' \) -delete
rm -rf "$DKMS_SRC/.tmp_versions" "$DKMS_SRC/.cache.mk"

if ! dkms add -m clevo-cc -v "$VERSION" >/dev/null 2>&1; then
  dkms status -m clevo-cc -v "$VERSION" >/dev/null 2>&1 || die "dkms add failed for clevo-cc/$VERSION"
fi
info "Building modules for kernel $(uname -r)…"
if ! dkms build -m clevo-cc -v "$VERSION" -k "$(uname -r)"; then
  die "DKMS build failed. Check /var/lib/dkms/clevo-cc/$VERSION/build/make.log (usually missing kernel headers)."
fi
dkms install -m clevo-cc -v "$VERSION" -k "$(uname -r)" --force >/dev/null || die "DKMS install failed."
ok "Kernel modules installed for $(uname -r)"

if command -v mokutil >/dev/null 2>&1 && mokutil --sb-state 2>/dev/null | grep -i "SecureBoot enabled" >/dev/null 2>&1; then
  warn "Secure Boot is enabled. DKMS modules must be signed with an enrolled MOK key to load."
fi

info "Reloading clevo-cc modules…"
for mod in clevo_cc_acpi clevo_cc_wmi clevo_cc_uniwill clevo_cc_core; do
  modprobe -r "$mod" >/dev/null 2>&1 || true
done
depmod -a >/dev/null 2>&1 || true
modprobe clevo_cc_core >/dev/null 2>&1 || true
for mod in clevo_cc_acpi clevo_cc_wmi clevo_cc_uniwill; do
  modprobe "$mod" >/dev/null 2>&1 || true
done
loaded_mods="$(lsmod 2>/dev/null | awk '/^clevo_cc_/ {print $1}' | tr '\n' ' ' || true)"
if [ -n "${loaded_mods// /}" ]; then
  ok "Modules loaded: $loaded_mods"
else
  warn "clevo_cc modules did not load (Secure Boot, kernel mismatch or unsupported hardware). The service still works with tuxedo-drivers or generic kbd_backlight LEDs."
fi

# ---------- Daemon + CLI ---------------------------------------------------
info "Installing service and command line tool…"
install -d -m 0755 /usr/libexec/clevo-cc /var/lib/clevo-cc
chmod 0700 /var/lib/clevo-cc
install -m 0755 "$DAEMON_BIN" /usr/libexec/clevo-cc/clevo-ccd
install -m 0755 "$CLI_BIN" /usr/libexec/clevo-cc/clevo-cc-cli
ln -sf /usr/libexec/clevo-cc/clevo-cc-cli /usr/bin/clevo-cc-cli
if [ -f "$ROOT_DIR/scripts/uninstall.sh" ]; then
  install -m 0755 "$ROOT_DIR/scripts/uninstall.sh" /usr/libexec/clevo-cc/uninstall.sh
fi

# Remove a previous GUI installation, if any (this project is service-only now).
rm -f /usr/bin/clevo-cc
rm -rf /opt/clevo-control-center
rm -f /usr/share/applications/clevo-control-center.desktop
rm -f /usr/share/icons/hicolor/scalable/apps/clevo-control-center.svg
rm -f /usr/share/icons/hicolor/512x512/apps/clevo-control-center.png

# Seed a sensible default config only when none exists.
if [ ! -f /var/lib/clevo-cc/config.json ]; then
  cat > /var/lib/clevo-cc/config.json <<'CONFIG'
{
  "restoreOnBoot": true,
  "restoreOnResume": true,
  "hotkeysEnabled": true,
  "closeToTray": false,
  "hotkeys": [
    { "action": "toggle", "key": "KEY_KBDILLUMTOGGLE", "modifiers": [] },
    { "action": "brightness_up", "key": "KEY_KBDILLUMUP", "modifiers": [] },
    { "action": "brightness_down", "key": "KEY_KBDILLUMDOWN", "modifiers": [] },
    { "action": "next_mode", "key": "KEY_LIGHTS_TOGGLE", "modifiers": [] }
  ],
  "profiles": [],
  "lastState": { "brightness": 255, "colors": [[0, 229, 255]], "mode": null, "keys": null },
  "lastBrightness": 255
}
CONFIG
  chmod 0600 /var/lib/clevo-cc/config.json
  ok "Seeded default config (cyan, full brightness, restore on boot/sleep, hotkeys on)"
fi

# ---------- systemd, D-Bus, modules-load -----------------------------------
install -d -m 0755 /etc/systemd/system /etc/dbus-1/system.d /etc/modules-load.d /usr/share/dbus-1/system-services
install -m 0644 "$ROOT_DIR/packaging/systemd/clevo-ccd.service" /etc/systemd/system/clevo-ccd.service
install -m 0644 "$ROOT_DIR/packaging/dbus/org.clevocc.ControlCenter.conf" /etc/dbus-1/system.d/org.clevocc.ControlCenter.conf
install -m 0644 "$ROOT_DIR/packaging/dbus/org.clevocc.ControlCenter.service" /usr/share/dbus-1/system-services/org.clevocc.ControlCenter.service
cat > /etc/modules-load.d/clevo-cc.conf <<'MODULES'
# Clevo Control Center keyboard backlight driver modules.
# Probes are harmless when the matching Clevo/Uniwill firmware interface is absent.
clevo_cc_core
clevo_cc_acpi
clevo_cc_wmi
clevo_cc_uniwill
MODULES
chmod 0644 /etc/modules-load.d/clevo-cc.conf

if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
  systemctl reload dbus-broker.service >/dev/null 2>&1 || systemctl reload dbus.service >/dev/null 2>&1 || true
  systemctl daemon-reload
  systemctl enable clevo-ccd.service >/dev/null 2>&1 || true
  if ! systemctl restart clevo-ccd.service; then
    warn "clevo-ccd.service failed to start. Recent log:"
    journalctl -u clevo-ccd.service -n 20 --no-pager >&2 || true
    die "Daemon failed to start."
  fi
  sleep 0.4
  if systemctl is-active --quiet clevo-ccd.service; then
    ok "clevo-ccd.service is active and enabled at boot (Restart=always)"
  else
    journalctl -u clevo-ccd.service -n 20 --no-pager >&2 || true
    die "clevo-ccd.service is not active."
  fi
else
  warn "systemd not detected. Files are installed and D-Bus activation can start the daemon on demand."
  warn "Start it manually with: /usr/libexec/clevo-cc/clevo-ccd &"
fi

echo
printf '%s%sClevo Control Center service %s installed.%s\n' "$BOLD" "$GREEN" "$VERSION" "$RESET"
cat <<EOF

  Keyboard control:  Fn brightness keys, Fn + / cycles colors (1-zone RGB keyboards)
  Status:            clevo-cc-cli status
  Set a color:       clevo-cc-cli color '#00E5FF'
  Set brightness:    clevo-cc-cli brightness 200   (or + / - / max / min)
  Toggle backlight:  clevo-cc-cli toggle
  Service status:    systemctl status clevo-ccd
  Uninstall:         sudo /usr/libexec/clevo-cc/uninstall.sh [--purge]
EOF
