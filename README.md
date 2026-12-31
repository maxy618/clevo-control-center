# Clevo Control Center — keyboard backlight service

A tiny, always-on Linux service for controlling keyboard backlight on Clevo-based and similar
laptops (Machenike, Hasee, Mechrevo, Tongfang/Uniwill, Clevo ODMs, …). No GUI, no Electron, no
Python, no AppImage: just a small DKMS kernel driver, a root service (`clevo-ccd`) and a ~2 MB
static CLI (`clevo-cc-cli`). Installed in one command, runs at boot, survives crashes
(`Restart=always`), restores your lighting after reboot and sleep, and makes the laptop's
keyboard hotkeys work everywhere (X11, Wayland, console — even with no desktop session).

## Install (one command)

```sh
curl -fsSL https://raw.githubusercontent.com/maxy618/clevo-control-center/main/install.sh | sudo bash
```

or manually:

```sh
curl -fL -o clevo-cc.tar.gz \
  https://github.com/maxy618/clevo-control-center/releases/latest/download/clevo-control-center-linux-x86_64.tar.gz
tar xzf clevo-cc.tar.gz && cd clevo-control-center-1.2.0
sudo ./scripts/install.sh
```

**What the installer does**

1. Installs DKMS, a compiler and kernel headers for the running kernel when missing
   (apt, dnf, pacman, zypper).
2. Installs and builds the `clevo-cc` kernel modules (`clevo_cc_core`, `clevo_cc_acpi`,
   `clevo_cc_wmi`, `clevo_cc_uniwill`) through DKMS, removes older versions, loads the modules
   and enables them at boot via `/etc/modules-load.d/clevo-cc.conf`.
3. Installs `/usr/libexec/clevo-cc/clevo-ccd`, `/usr/libexec/clevo-cc/clevo-cc-cli` and the
   `/usr/bin/clevo-cc-cli` symlink.
4. Installs and enables `clevo-ccd.service` (`Restart=always`), D-Bus policy/activation and a
   default config: **cyan at full brightness, restore after boot/sleep, hotkeys enabled**.
5. Removes leftovers of any older GUI installation.

Requirements: x86_64 Linux with D-Bus; systemd recommended (for boot autostart and automatic
restart; without systemd the daemon can still be started via D-Bus activation). Secure Boot
users must sign the DKMS modules with their own MOK key.

## Keyboard controls

Hotkeys are handled by `clevo-ccd` directly from `/dev/input/event*`, so they work without a
desktop environment, without the control window, and on both X11 and Wayland.

| Key (default binding) | Action |
| --- | --- |
| `KEY_LIGHTS_TOGGLE` — lighting key, on many Clevo laptops **Fn + /** | **1-zone RGB Clevo keyboards** (e.g. Machenike L15C): cycles the 8 standard colors in the kernel — these keyboards have no firmware effects. **3-zone RGB Clevo / ITE 8291 keyboards**: cycles the firmware effects via the service. |
| `KEY_KBDILLUMUP` | Brightness +10 % (one step on discrete white backlights) |
| `KEY_KBDILLUMDOWN` | Brightness −10 % (one step) |
| `KEY_KBDILLUMTOGGLE` | Backlight on/off; turning on restores the last brightness |

The exact Fn symbols depend on the laptop model. The service listens for the standard
`KEY_KBDILLUM*` and `KEY_LIGHTS_TOGGLE` events emitted by the Clevo driver input device.
Bindings, brightness steps and the enabled switch are stored in `/var/lib/clevo-cc/config.json`.

## Changing color and brightness from the terminal

```sh
clevo-cc-cli status                      # device, driver, brightness, color, effect
clevo-cc-cli doctor                      # full diagnostics (LEDs, modules, drivers, ITE/backlight info)
clevo-cc-cli color '#FF8800'             # any RGB color for the keyboard (all zones)
clevo-cc-cli color '#00E5FF' 2           # single zone on multi-zone RGB keyboards
clevo-cc-cli brightness 200              # raw level 0..max (RGB Clevo: 0..255, ITE: 0..50, white: 0..2/5)
clevo-cc-cli brightness -                # step down 10 % (use + to step up, max, min)
clevo-cc-cli on | off | toggle
clevo-cc-cli mode wave                   # effects on keyboards that expose them
clevo-cc-cli profile save "Cyan"         # optional profiles (apply/delete/list)
clevo-cc-cli keys set '#FF0000' 2 3      # per-key RGB (ITE 8291 keyboards, 1-based row/column)
```

On full-range RGB backlights (`brightnessLevels > 20`) the CLI and hotkeys step brightness by
10 %; discrete white backlights keep their native steps. Exit code `69` means the daemon is not
reachable.

## Service management

```sh
systemctl status clevo-ccd               # is the always-on service running?
systemctl restart clevo-ccd              # restart (state is restored from config)
journalctl -u clevo-ccd -n 50 --no-pager # logs
sudo /usr/libexec/clevo-cc/uninstall.sh  # remove service + driver, keep settings
sudo /usr/libexec/clevo-cc/uninstall.sh --purge  # also delete /var/lib/clevo-cc
```

The daemon runs as root with systemd hardening (`ProtectSystem=strict`, `ProtectHome`,
`NoNewPrivileges`, `PrivateTmp`, `RestrictAddressFamilies=AF_UNIX`), reads `/dev/input` for
hotkeys and talks to the hardware through sysfs/hidraw. It re-reads the hardware every 300 ms,
so changes made by hotkeys or other tools show up immediately, and it reapplies the saved state
after resume (detected from a >5 s jump in `CLOCK_BOOTTIME`).

## Supported hardware

| Platform / driver | Backlight | What works | Provided by |
| --- | --- | --- | --- |
| Clevo ACPI (`CLV0001`) — Machenike L15C, Hasee, Clevo/Sager, many ODM models | white, 1-zone RGB, 3-zone RGB | power, brightness, colors, effects on 3-zone RGB, Fn hotkeys | bundled `clevo_cc_acpi` + `clevo_cc_core` |
| Clevo WMI (`ABBC0F6D…`) — older Clevo models | white, RGB zones | power, brightness, color, effects (when exposed) | bundled `clevo_cc_wmi` + `clevo_cc_core` |
| Uniwill / Tongfang WMI — Mechrevo, some Machenike/Hasee/Tongfang, XMG/TUXEDO | white, 1-zone RGB | power, brightness, color | bundled `clevo_cc_uniwill` + `clevo_cc_core` |
| ITE 8291 USB HID (`048d:6004`, `6006`, `600a`, `600b`, `ce00`) | per-key RGB, 6 × 21 matrix | power, brightness 0..50, per-key colors, gradients, 10 firmware effects | userspace `hidraw` backend in `clevo-ccd` (no extra module) |
| Existing `tuxedo-drivers` installation | depends on driver | whatever it exposes via `rgb:`/`white:` LEDs and `kbd_backlight_mode` | detected automatically |
| Generic LED class backlight (`*kbd_backlight*`) | white / single-zone RGB | power, brightness, color (if `multi_intensity` exists) | any kernel driver |

The installer's DKMS modules are derived from
[`tuxedo-drivers`](https://github.com/tuxedocomputers/tuxedo-drivers) (GPL-2.0+, Copyright TUXEDO
Computers GmbH) with the TUXEDO-only DMI/CPU gate removed, modules/symbols renamed to `clevo_cc_*`
so they coexist with `tuxedo-drivers`, Clevo's `kbd_backlight_mode` exposed only for 3-zone RGB
keyboards that actually implement firmware effects, and 1-zone RGB lighting keys cycling the
standard colors in the kernel as before. See `driver/README.md` and
`driver/LICENSE.tuxedo-drivers`.

## Troubleshooting

**No backlight detected / hotkeys do nothing**

```sh
clevo-cc-cli doctor
systemctl status clevo-ccd --no-pager
sudo dkms status clevo-cc
lsmod | grep clevo_cc
ls /sys/class/leds | grep kbd
```

- `dkms status` should show `clevo-cc/1.2.0` installed for the running kernel. After a kernel
  update DKMS rebuilds automatically; otherwise run `sudo dkms autoinstall`.
- If the modules are not loaded: `sudo modprobe clevo_cc_core clevo_cc_acpi clevo_cc_wmi
  clevo_cc_uniwill`.
- If an existing `tuxedo-drivers` package owns the Clevo device, the service still works with the
  LED class devices it exposes.
- DKMS build failures are usually missing kernel headers: `linux-headers-$(uname -r)` (Debian/
  Ubuntu), `kernel-devel-$(uname -r)` (Fedora), `linux-headers`/`linux-lts-headers` (Arch),
  `kernel-devel` (openSUSE). Build log: `/var/lib/dkms/clevo-cc/1.2.0/build/make.log`.

**Service is not running**

```sh
sudo systemctl enable --now clevo-ccd
journalctl -u clevo-ccd -n 50 --no-pager
```

**I want the daemon to pick up a manual config edit**

```sh
clevo-cc-cli reload
```

**Config is corrupt** — it is backed up to `config.json.bak` and defaults are used; a warning
appears in `clevo-cc-cli status` and `clevo-cc-cli doctor`.

## Building from source

```sh
# Backend (daemon + CLI), 40 tests including D-Bus end-to-end and ITE mock transport
cd backend
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
# optional fully static binaries:
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl

# Kernel modules compile check
cd ../driver && make -j"$(nproc)" && make clean

# Release archive (static binaries + driver + installer)
cd .. && ./scripts/build-release.sh
```

`scripts/build-release.sh` creates `dist/clevo-control-center-linux-x86_64.tar.gz` (about 2 MB
compressed) and `dist/SHA256SUMS`; the release workflow uploads both to GitHub Releases so the
one-line installer always fetches the latest version.

Repository layout:

```
install.sh        one-line bootstrapper (downloads latest release and runs its installer)
scripts/          install.sh (full installer), uninstall.sh, build-release.sh
driver/           DKMS kernel modules (Clevo ACPI/WMI + Uniwill WMI), GPL-2.0+
backend/          Rust service clevo-ccd, clevo-cc-cli and shared library (zbus, serde, clap)
packaging/        systemd unit, D-Bus policy/activation
```

## Credits & license

- **Clevo/Uniwill driver:** derived from
  [`tuxedo-drivers`](https://github.com/tuxedocomputers/tuxedo-drivers), Copyright TUXEDO
  Computers GmbH, GPL-2.0+ — see `driver/LICENSE.tuxedo-drivers`.
- **ITE 8291 protocol:** follows the community documentation from
  [`ite8291r3-ctl`](https://github.com/pobrn/ite8291r3-ctl) (GPL-2.0) and the ITE 8291 driver in
  `tuxedo-drivers`.
- **Project:** GPL-2.0-or-later, see `LICENSE`.

Unofficial project; not affiliated with Clevo, TUXEDO Computers, Machenike, Hasee, Mechrevo or
any other laptop brand.
