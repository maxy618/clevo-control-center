#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Builds the service-only release archive:
#   dist/clevo-control-center-linux-x86_64.tar.gz
#   dist/SHA256SUMS
#
# Uses static musl binaries when the rustup musl target is installed, otherwise
# falls back to the glibc release build.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$ROOT_DIR"

VERSION="$(sed -n 's/^PACKAGE_VERSION="\(.*\)"/\1/p' driver/dkms.conf | head -n1)"
echo "==> Building Clevo Control Center service $VERSION"

# 1. Backend (daemon + CLI)
echo "==> Building Rust backend (clevo-ccd, clevo-cc-cli)"
pushd backend >/dev/null
if rustup target list --installed 2>/dev/null | grep -q '^x86_64-unknown-linux-musl$'; then
  TARGET_DIR="target/x86_64-unknown-linux-musl/release"
  cargo build --release --locked --target x86_64-unknown-linux-musl
else
  TARGET_DIR="target/release"
  cargo build --release --locked
fi
popd >/dev/null

# 2. Kernel modules compile check (does not install)
echo "==> Checking kernel module build"
if [ -d "/lib/modules/$(uname -r)/build" ]; then
  make -C driver -j"$(nproc)" >/dev/null
  make -C driver clean >/dev/null
else
  echo "    (skipped: kernel headers for $(uname -r) are not installed)"
fi

# 3. Assemble release archive
echo "==> Assembling release archive"
rm -rf dist
STAGE="dist/clevo-control-center-$VERSION"
mkdir -p "$STAGE/bin" "$STAGE/packaging/systemd" "$STAGE/packaging/dbus" "$STAGE/scripts"
cp "backend/$TARGET_DIR/clevo-ccd" "$STAGE/bin/clevo-ccd"
cp "backend/$TARGET_DIR/clevo-cc-cli" "$STAGE/bin/clevo-cc-cli"
chmod 0755 "$STAGE/bin/"*
cp -a driver "$STAGE/driver"
cp packaging/systemd/clevo-ccd.service "$STAGE/packaging/systemd/"
cp packaging/dbus/org.clevocc.ControlCenter.conf "$STAGE/packaging/dbus/"
cp packaging/dbus/org.clevocc.ControlCenter.service "$STAGE/packaging/dbus/"
cp scripts/install.sh scripts/uninstall.sh "$STAGE/scripts/"
cp install.sh "$STAGE/install.sh"
cp README.md LICENSE "$STAGE/"
chmod 0755 "$STAGE/scripts/install.sh" "$STAGE/scripts/uninstall.sh" "$STAGE/install.sh"
# Strip build leftovers from the driver copy.
rm -rf "$STAGE/driver/.tmp_versions"
find "$STAGE/driver" -maxdepth 1 -type f \( -name '*.ko' -o -name '*.o' -o -name '*.mod' -o -name '*.mod.c' -o -name 'Module.*' -o -name 'modules.order' -o -name '.*.cmd' \) -delete

TARBALL="dist/clevo-control-center-linux-x86_64.tar.gz"
tar -C dist -czf "$TARBALL" "clevo-control-center-$VERSION"
rm -rf "$STAGE"
( cd dist && sha256sum "$(basename "$TARBALL")" > SHA256SUMS )

echo
echo "Artifacts:"
ls -lh dist/
