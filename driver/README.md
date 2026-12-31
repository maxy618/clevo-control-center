# clevo-cc kernel modules

DKMS kernel driver for the **Clevo Control Center** keyboard-backlight stack.

It is derived from the Clevo and Uniwill keyboard/backlight code of
[`tuxedo-drivers`](https://github.com/tuxedocomputers/tuxedo-drivers) (GPL-2.0+,
Copyright TUXEDO Computers GmbH) with the following changes:

- the TUXEDO-only DMI/CPU compatibility gate was removed, so the driver binds on
  any machine exposing the matching Clevo ACPI (`CLV0001`) / Clevo WMI
  (`ABBC0F6D-…`) / Uniwill WMI GUIDs;
- module and exported symbol names were prefixed with `clevo_cc_` so the modules
  can coexist with an installed `tuxedo-drivers` package;
- the platform/input device is called `clevo_cc` / "Clevo Control Center Keyboard";
- the `kbd_backlight_mode` sysfs attribute is exposed only for 3-zone RGB
  keyboards that implement firmware effects; 1-zone RGB keyboards have no
  effects, so their lighting key keeps cycling the standard colours in the
  kernel and no mode attribute is created.

The original license text and copyright notice are kept in
`LICENSE.tuxedo-drivers`, and every source file retains its SPDX header.

## Modules

| Module | Purpose | Auto-loads on |
|--------|---------|---------------|
| `clevo_cc_core` | LED class devices (`rgb:kbd_backlight*`, `white:kbd_backlight`), input device for Fn keys, `kbd_backlight_mode` (3-zone RGB only) | dependency |
| `clevo_cc_acpi` | Clevo ACPI `_DSM` interface (`CLV0001`) | `acpi:CLV0001:*` |
| `clevo_cc_wmi` | Older Clevo WMI interface (`ABBC0F6D…`) | WMI GUID |
| `clevo_cc_uniwill` | Uniwill/Tongfang WMI interface (RGB/white keyboards) | Uniwill WMI GUIDs |

## Sysfs interface

- `/sys/class/leds/white:kbd_backlight` — white-only backlight (`brightness` 0..2 or 0..5)
- `/sys/class/leds/rgb:kbd_backlight`, `rgb:kbd_backlight_1`, `rgb:kbd_backlight_2` —
  RGB zone(s): `brightness` (0..10), `multi_intensity` (RGB 0..255 per channel)
- `/sys/devices/platform/clevo_cc/kbd_backlight_mode` — present on 3-zone RGB
  keyboards only: Clevo lighting effect id
  `0 CUSTOM, 1 BREATHE, 2 CYCLE, 3 DANCE, 4 FLASH, 5 RANDOM_COLOR, 6 TEMPO, 7 WAVE`

## Build

```sh
make                      # against /lib/modules/$(uname -r)/build
sudo make install         # optional manual install (modules_install + depmod)
```

The installer uses DKMS (`dkms.conf`, package `clevo-cc/1.0.0`).

> **Warning:** these modules talk directly to the embedded controller (EC) / ACPI
> firmware. The code works on Clevo and Uniwill hardware and is shared with
> tuxedo-drivers, but unsupported models are used at your own risk.
