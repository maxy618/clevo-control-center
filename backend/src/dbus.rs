// SPDX-License-Identifier: GPL-2.0-or-later
//! D-Bus client proxy for the Clevo Control Center daemon.

/// Client-side proxy generated from the daemon interface definition.
#[zbus::proxy(
    interface = "org.clevocc.ControlCenter",
    default_service = "org.clevocc.ControlCenter",
    default_path = "/org/clevocc/ControlCenter"
)]
pub trait ControlCenter {
    async fn get_state(&self) -> zbus::Result<String>;
    async fn get_diagnostics(&self) -> zbus::Result<String>;
    async fn set_brightness(&self, level: u32) -> zbus::Result<()>;
    async fn set_power(&self, on: bool) -> zbus::Result<()>;
    async fn toggle_power(&self) -> zbus::Result<()>;
    async fn set_zone_color(&self, zone: u32, r: u8, g: u8, b: u8) -> zbus::Result<()>;
    async fn set_mode(&self, mode: i32) -> zbus::Result<()>;
    async fn next_mode(&self) -> zbus::Result<()>;
    async fn set_key_color(&self, row: u32, col: u32, r: u8, g: u8, b: u8) -> zbus::Result<()>;
    async fn set_key_matrix(&self, json: &str) -> zbus::Result<()>;
    async fn save_profile(&self, name: &str) -> zbus::Result<()>;
    async fn apply_profile(&self, name: &str) -> zbus::Result<()>;
    async fn delete_profile(&self, name: &str) -> zbus::Result<()>;
    async fn set_settings(&self, json: &str) -> zbus::Result<()>;
    async fn start_capture(&self, timeout_secs: u32) -> zbus::Result<()>;
    async fn poll_capture(&self) -> zbus::Result<String>;
    async fn cancel_capture(&self) -> zbus::Result<()>;
    async fn reload(&self) -> zbus::Result<()>;
}
