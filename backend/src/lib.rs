// SPDX-License-Identifier: GPL-2.0-or-later
//! Core library for Clevo Control Center: sysfs hardware backend, persistent
//! configuration, hotkey logic and the D-Bus service contract.

pub mod app;
pub mod config;
pub mod dbus;
pub mod error;
pub mod evdev;
pub mod hotkeys;
pub mod hw;
pub mod ite;
pub mod keymap;
pub mod sysfs;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DBUS_SERVICE: &str = "org.clevocc.ControlCenter";
pub const DBUS_PATH: &str = "/org/clevocc/ControlCenter";
pub const DBUS_INTERFACE: &str = "org.clevocc.ControlCenter";
pub const DEFAULT_CONFIG_PATH: &str = "/var/lib/clevo-cc/config.json";
pub const DEFAULT_SYSFS_ROOT: &str = "/sys";
