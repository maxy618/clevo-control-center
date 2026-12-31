// SPDX-License-Identifier: GPL-2.0-or-later
//! Application state shared by the D-Bus daemon, CLI tests and hotkey handler.

use crate::config::{
    is_valid_action, validate_hotkeys, validate_profile_name, Config, HotkeyBinding,
    PersistedState, Profile,
};
use crate::error::{Error, Result};
use crate::hw::HwBackend;
use crate::keymap::{code_for_name, name_for_code, Modifiers};
use crate::sysfs::{self, Capabilities, HardwareState};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentState {
    pub power: bool,
    pub brightness: u32,
    pub last_brightness: u32,
    pub colors: Vec<[u8; 3]>,
    pub mode: Option<u32>,
    pub mode_name: Option<String>,
    /// Per-key RGB matrix (row-major, `matrixRows * matrixCols` entries).
    pub keys: Option<Vec<[u8; 3]>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileView {
    pub name: String,
    pub brightness: u32,
    pub colors: Vec<[u8; 3]>,
    pub mode: Option<u32>,
    pub mode_name: Option<String>,
    pub keys: Option<Vec<[u8; 3]>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub restore_on_boot: bool,
    pub restore_on_resume: bool,
    pub hotkeys_enabled: bool,
    pub close_to_tray: bool,
    pub hotkeys: Vec<HotkeyBinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyStatus {
    pub available: bool,
    pub capture_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateResponse {
    pub version: String,
    pub driver_ready: bool,
    pub error: Option<String>,
    pub device: sysfs::DeviceInfo,
    pub backend: sysfs::BackendInfo,
    pub capabilities: Capabilities,
    pub state: CurrentState,
    pub profiles: Vec<ProfileView>,
    pub settings: SettingsView,
    pub hotkeys: HotkeyStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CapturedKey {
    pub key: String,
    pub modifiers: Vec<String>,
}

#[derive(Debug)]
pub enum KeyPressResult {
    Ignored,
    Captured(CapturedKey),
    Action { action: String, result: Result<()> },
}

struct CaptureSession {
    started: Instant,
    timeout: Duration,
    result: Option<CapturedKey>,
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SettingsUpdate {
    restore_on_boot: Option<bool>,
    restore_on_resume: Option<bool>,
    hotkeys_enabled: Option<bool>,
    close_to_tray: Option<bool>,
    hotkeys: Option<Vec<HotkeyBinding>>,
}

pub struct App {
    sysfs_root: PathBuf,
    config_path: PathBuf,
    hw: HwBackend,
    config: Config,
    warnings: Vec<String>,
    last_brightness: Option<u32>,
    desired: Option<PersistedState>,
    boot_restore_pending: bool,
    capture: Option<CaptureSession>,
    last_boottime_ms: u64,
}

pub fn boottime_ms() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: valid pointer to a timespec on the stack.
    unsafe {
        libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts);
    }
    (ts.tv_sec as u64) * 1000 + (ts.tv_nsec as u64) / 1_000_000
}

impl App {
    pub fn new(sysfs_root: impl AsRef<Path>, config_path: impl AsRef<Path>) -> Self {
        let sysfs_root = sysfs_root.as_ref().to_path_buf();
        let config_path = config_path.as_ref().to_path_buf();
        let hw = HwBackend::detect(&sysfs_root);
        let (config, warnings) = Config::load(&config_path);
        let desired = config.last_state.clone();
        let last_brightness = config.last_brightness.filter(|v| *v > 0);
        let boot_restore_pending = config.restore_on_boot && desired.is_some();
        App {
            sysfs_root,
            config_path,
            hw,
            config,
            warnings,
            last_brightness,
            desired,
            boot_restore_pending,
            capture: None,
            last_boottime_ms: boottime_ms(),
        }
    }

    pub fn sysfs_root(&self) -> &Path {
        &self.sysfs_root
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub fn add_warning(&mut self, warning: impl Into<String>) {
        let w = warning.into();
        if self.warnings.last() == Some(&w) {
            return;
        }
        self.warnings.push(w);
        let len = self.warnings.len();
        if len > 8 {
            self.warnings.drain(0..len - 8);
        }
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    fn effective_last(&self, caps: &Capabilities, hw: &HardwareState) -> u32 {
        let max = caps.brightness_levels.max(1);
        if let Some(v) = self.last_brightness.filter(|v| *v > 0) {
            return v.clamp(1, max);
        }
        if hw.brightness > 0 {
            return hw.brightness.clamp(1, max);
        }
        max
    }

    fn persist_desired(&mut self, caps: &Capabilities, hw: &HardwareState) -> Result<()> {
        let max = caps.brightness_levels.max(1);
        if hw.brightness > 0 {
            self.last_brightness = Some(hw.brightness.min(max));
        }
        let persisted = PersistedState {
            brightness: hw.brightness.min(max),
            colors: if caps.rgb {
                hw.colors.clone()
            } else {
                Vec::new()
            },
            mode: if caps.modes.is_empty() { None } else { hw.mode },
            keys: if caps.per_key { hw.keys.clone() } else { None },
        };
        self.desired = Some(persisted.clone());
        self.config.last_state = Some(persisted);
        self.config.last_brightness = self.last_brightness;
        self.config.save(&self.config_path)
    }

    /// Apply a persisted state (boot/resume restore or profile) to hardware.
    fn apply_persisted(&mut self, caps: &Capabilities, p: &PersistedState) -> Result<()> {
        let max = caps.brightness_levels.max(1);
        let target = p.brightness.min(max);
        let wanted_mode = p.mode.unwrap_or(0);
        let mode_valid = caps.modes.iter().any(|m| m.id == wanted_mode);
        let mode = if mode_valid { wanted_mode } else { 0 };

        if caps.per_key {
            if mode != 0 {
                self.hw.set_mode(mode)?;
            } else if let Some(keys) = &p.keys {
                if !keys.is_empty() {
                    self.hw.set_key_matrix(keys)?;
                } else if !p.colors.is_empty() {
                    self.hw.set_color(0, p.colors[0])?;
                } else {
                    self.hw.set_mode(0)?;
                }
            } else if !p.colors.is_empty() {
                self.hw.set_color(0, p.colors[0])?;
            } else {
                self.hw.set_mode(0)?;
            }
        } else {
            // Restore stored zone colors first so they are available when the
            // keyboard returns to the Static/Custom mode; then select the effect.
            if caps.rgb && !p.colors.is_empty() {
                for (zone, color) in p.colors.iter().enumerate().take(caps.zones) {
                    self.hw.set_color(zone as u32, *color)?;
                }
            }
            if !caps.modes.is_empty() && p.mode.is_some() {
                self.hw.set_mode(mode)?;
            }
        }
        self.hw.set_brightness(target)?;
        if target > 0 {
            self.last_brightness = Some(target);
        }
        Ok(())
    }

    /// Background maintenance: restore-on-boot, resume detection and
    /// remember the current brightness for toggle. `now_ms` is CLOCK_BOOTTIME.
    pub fn tick_at(&mut self, now_ms: u64) {
        let resumed = now_ms.saturating_sub(self.last_boottime_ms) > 5000;
        self.last_boottime_ms = now_ms;

        let Ok(caps) = self.hw.capabilities() else {
            return;
        };
        let Ok(hw) = self.hw.read_state() else {
            return;
        };
        if hw.brightness > 0 {
            self.last_brightness = Some(hw.brightness.min(caps.brightness_levels.max(1)));
        }

        if self.boot_restore_pending {
            if self.config.restore_on_boot {
                if let Some(p) = self.desired.clone() {
                    if let Err(e) = self.apply_persisted(&caps, &p) {
                        self.add_warning(format!(
                            "Could not restore keyboard lighting on boot: {e}"
                        ));
                    }
                }
            }
            self.boot_restore_pending = false;
        }

        if resumed && self.config.restore_on_resume {
            if let Some(p) = self.desired.clone() {
                if let Err(e) = self.apply_persisted(&caps, &p) {
                    self.add_warning(format!(
                        "Could not restore keyboard lighting after resume: {e}"
                    ));
                }
            }
        }
    }

    pub fn tick(&mut self) {
        self.tick_at(boottime_ms());
    }

    pub fn state(&mut self) -> StateResponse {
        let device = sysfs::read_device_info(&self.sysfs_root);
        let caps_res = self.hw.capabilities();
        let (caps, mut error) = match caps_res {
            Ok(c) => (c, None),
            Err(e) => (Capabilities::empty(), Some(e.to_string())),
        };
        let mut hw_state: Option<HardwareState> = None;
        if error.is_none() {
            match self.hw.read_state() {
                Ok(s) => hw_state = Some(s),
                Err(e) => error = Some(e.to_string()),
            }
        }
        if let Some(s) = &hw_state {
            if s.brightness > 0 {
                let max = caps.brightness_levels.max(1);
                self.last_brightness = Some(s.brightness.min(max));
            }
        }

        let mut backend = self.hw.backend_info();
        backend.warnings.extend(self.warnings.iter().cloned());

        let current = match &hw_state {
            Some(h) => CurrentState {
                power: h.power,
                brightness: h.brightness,
                last_brightness: self.effective_last(&caps, h),
                colors: h.colors.clone(),
                mode: h.mode,
                mode_name: h.mode.map(|m| self.hw.mode_name(m)),
                keys: h.keys.clone(),
            },
            None => CurrentState {
                power: false,
                brightness: 0,
                last_brightness: 0,
                colors: Vec::new(),
                mode: None,
                mode_name: None,
                keys: None,
            },
        };

        let raw_profiles = self.config.profiles.clone();
        let profiles = raw_profiles
            .iter()
            .map(|p| ProfileView {
                name: p.name.clone(),
                brightness: p.brightness,
                colors: p.colors.clone(),
                mode: p.mode,
                mode_name: p.mode.map(|m| self.hw.mode_name(m)),
                keys: p.keys.clone(),
            })
            .collect();

        let settings = SettingsView {
            restore_on_boot: self.config.restore_on_boot,
            restore_on_resume: self.config.restore_on_resume,
            hotkeys_enabled: self.config.hotkeys_enabled,
            close_to_tray: self.config.close_to_tray,
            hotkeys: self.config.hotkeys.clone(),
        };

        let driver_ready = hw_state.is_some() && error.is_none();

        StateResponse {
            version: crate::VERSION.to_string(),
            driver_ready,
            error,
            device,
            backend,
            capabilities: caps,
            state: current,
            profiles,
            settings,
            hotkeys: HotkeyStatus {
                available: true,
                capture_active: self.capture.is_some(),
            },
        }
    }

    pub fn state_json(&mut self) -> String {
        serde_json::to_string(&self.state()).unwrap_or_else(|e| {
            format!(
                r#"{{"version":"{}","driverReady":false,"error":"State serialization failed: {}"}}"#,
                crate::VERSION,
                e
            )
        })
    }

    pub fn diagnostics_json(&mut self) -> String {
        let mut v = self.hw.diagnostics(&self.sysfs_root, &self.config_path);
        if let Some(obj) = v.as_object_mut() {
            obj.insert(
                "daemon".into(),
                serde_json::json!({
                    "version": crate::VERSION,
                    "warnings": self.warnings,
                    "desired": self.desired,
                    "lastBrightness": self.last_brightness,
                    "bootRestorePending": self.boot_restore_pending,
                    "backendKind": if self.hw.is_ite() { "ite8291" } else { "sysfs-leds" },
                    "settings": {
                        "restoreOnBoot": self.config.restore_on_boot,
                        "restoreOnResume": self.config.restore_on_resume,
                        "hotkeysEnabled": self.config.hotkeys_enabled,
                    }
                }),
            );
        }
        v.to_string()
    }

    pub fn set_brightness(&mut self, level: u32) -> Result<()> {
        let caps = self.hw.capabilities()?;
        let level = level.min(caps.brightness_levels.max(1));
        self.hw.set_brightness(level)?;
        let hw = self.hw.read_state()?;
        self.persist_desired(&caps, &hw)
    }

    pub fn set_power(&mut self, on: bool) -> Result<()> {
        let caps = self.hw.capabilities()?;
        let hw = self.hw.read_state()?;
        if on {
            if hw.brightness == 0 {
                let lvl = self
                    .effective_last(&caps, &hw)
                    .clamp(1, caps.brightness_levels.max(1));
                self.set_brightness(lvl)?;
            }
        } else if hw.brightness != 0 {
            self.set_brightness(0)?;
        }
        Ok(())
    }

    pub fn toggle(&mut self) -> Result<()> {
        let caps = self.hw.capabilities()?;
        let hw = self.hw.read_state()?;
        if hw.brightness > 0 {
            self.set_brightness(0)
        } else {
            let lvl = self
                .effective_last(&caps, &hw)
                .clamp(1, caps.brightness_levels.max(1));
            self.set_brightness(lvl)
        }
    }

    pub fn brightness_step(&mut self, delta: i32) -> Result<()> {
        let caps = self.hw.capabilities()?;
        let hw = self.hw.read_state()?;
        let max = caps.brightness_levels.max(1) as i32;
        if hw.brightness == 0 {
            if delta > 0 {
                let lvl = self
                    .effective_last(&caps, &hw)
                    .clamp(1, caps.brightness_levels.max(1));
                self.set_brightness(lvl)
            } else {
                Ok(())
            }
        } else {
            // Full-range RGB backlights (0..255) step by 10% per key press so
            // hotkeys and brightness +/- feel useful instead of moving by 1/255.
            let step = if max > 20 { (max / 10).max(1) } else { 1 };
            let new = (hw.brightness as i32 + delta * step).clamp(0, max) as u32;
            if new == hw.brightness {
                Ok(())
            } else {
                self.set_brightness(new)
            }
        }
    }

    pub fn set_zone_color(&mut self, zone: u32, rgb: [u8; 3]) -> Result<()> {
        let caps = self.hw.capabilities()?;
        let hw = self.hw.read_state()?;
        if !caps.rgb {
            return Err(Error::invalid("This keyboard has a white-only backlight"));
        }
        if zone as usize >= caps.zones {
            return Err(Error::invalid(format!(
                "Color zone {zone} does not exist (keyboard has {} zone(s))",
                caps.zones
            )));
        }
        if hw.brightness == 0 {
            let lvl = self
                .effective_last(&caps, &hw)
                .clamp(1, caps.brightness_levels.max(1));
            self.hw.set_brightness(lvl)?;
        }
        if caps.per_key {
            self.hw.set_color(0, rgb)?;
        } else {
            if !caps.modes.is_empty() && hw.mode.unwrap_or(0) != 0 {
                self.hw.set_mode(0)?;
            }
            self.hw.set_color(zone, rgb)?;
        }
        let hw2 = self.hw.read_state()?;
        self.persist_desired(&caps, &hw2)
    }

    pub fn set_mode(&mut self, mode: u32) -> Result<()> {
        let caps = self.hw.capabilities()?;
        if caps.modes.is_empty() {
            return Err(Error::invalid(
                "This keyboard does not expose lighting modes",
            ));
        }
        if !caps.modes.iter().any(|m| m.id == mode) {
            let list: Vec<String> = caps
                .modes
                .iter()
                .map(|m| format!("{}={}", m.id, m.name))
                .collect();
            return Err(Error::invalid(format!(
                "Unknown mode {mode}; available: {}",
                list.join(", ")
            )));
        }
        let hw = self.hw.read_state()?;
        if hw.brightness == 0 {
            let lvl = self
                .effective_last(&caps, &hw)
                .clamp(1, caps.brightness_levels.max(1));
            self.hw.set_brightness(lvl)?;
        }
        // Returning to Static/Custom after an effect: re-apply the last chosen
        // zone colors in case the firmware reset them while the effect was active.
        if !caps.per_key && mode == 0 && caps.rgb {
            if let Some(desired) = self.desired.clone() {
                for (zone, color) in desired.colors.iter().enumerate().take(caps.zones) {
                    self.hw.set_color(zone as u32, *color)?;
                }
            }
        }
        self.hw.set_mode(mode)?;
        let hw2 = self.hw.read_state()?;
        self.persist_desired(&caps, &hw2)
    }

    pub fn next_mode(&mut self) -> Result<()> {
        let caps = self.hw.capabilities()?;
        if caps.modes.is_empty() {
            return Err(Error::invalid(
                "This keyboard does not expose lighting modes",
            ));
        }
        let hw = self.hw.read_state()?;
        let cur = hw.mode.unwrap_or(caps.modes[0].id);
        let idx = caps.modes.iter().position(|m| m.id == cur).unwrap_or(0);
        let next = caps.modes[(idx + 1) % caps.modes.len()].id;
        self.set_mode(next)
    }

    pub fn set_key_color(&mut self, row: u32, col: u32, rgb: [u8; 3]) -> Result<()> {
        let caps = self.hw.capabilities()?;
        if !caps.per_key {
            return Err(Error::invalid(
                "Per-key RGB is not supported by this keyboard",
            ));
        }
        if row as usize >= caps.matrix_rows || col as usize >= caps.matrix_cols {
            return Err(Error::invalid(format!(
                "Key index out of range: row {row}, column {col} (matrix is {}x{})",
                caps.matrix_rows, caps.matrix_cols
            )));
        }
        let hw = self.hw.read_state()?;
        if hw.brightness == 0 {
            let lvl = self
                .effective_last(&caps, &hw)
                .clamp(1, caps.brightness_levels.max(1));
            self.hw.set_brightness(lvl)?;
        }
        self.hw.set_key_color(row, col, rgb)?;
        let hw2 = self.hw.read_state()?;
        self.persist_desired(&caps, &hw2)
    }

    pub fn set_key_matrix(&mut self, colors: &[[u8; 3]]) -> Result<()> {
        let caps = self.hw.capabilities()?;
        if !caps.per_key {
            return Err(Error::invalid(
                "Per-key RGB is not supported by this keyboard",
            ));
        }
        let expected = caps.matrix_rows * caps.matrix_cols;
        if colors.len() != expected {
            return Err(Error::invalid(format!(
                "Key matrix must have {expected} entries ({}x{}), got {}",
                caps.matrix_rows,
                caps.matrix_cols,
                colors.len()
            )));
        }
        let hw = self.hw.read_state()?;
        if hw.brightness == 0 {
            let lvl = self
                .effective_last(&caps, &hw)
                .clamp(1, caps.brightness_levels.max(1));
            self.hw.set_brightness(lvl)?;
        }
        self.hw.set_key_matrix(colors)?;
        let hw2 = self.hw.read_state()?;
        self.persist_desired(&caps, &hw2)
    }

    pub fn set_key_matrix_json(&mut self, json: &str) -> Result<()> {
        let colors: Vec<[u8; 3]> = serde_json::from_str(json)
            .map_err(|e| Error::invalid(format!("Invalid key matrix JSON: {e}")))?;
        self.set_key_matrix(&colors)
    }

    pub fn save_profile(&mut self, name: &str) -> Result<()> {
        let name = validate_profile_name(name)?;
        let caps = self.hw.capabilities()?;
        let hw = self.hw.read_state()?;
        let profile = Profile {
            name: name.clone(),
            brightness: hw.brightness.min(caps.brightness_levels.max(1)),
            colors: if caps.rgb { hw.colors } else { Vec::new() },
            mode: if caps.modes.is_empty() { None } else { hw.mode },
            keys: if caps.per_key { hw.keys } else { None },
        };
        if let Some(existing) = self.config.profiles.iter_mut().find(|p| p.name == name) {
            *existing = profile;
        } else {
            self.config.profiles.push(profile);
        }
        self.config.save(&self.config_path)
    }

    pub fn apply_profile(&mut self, name: &str) -> Result<()> {
        let profile = self
            .config
            .profiles
            .iter()
            .find(|p| p.name == name)
            .cloned()
            .ok_or_else(|| Error::invalid(format!("Profile '{name}' not found")))?;
        let caps = self.hw.capabilities()?;
        let persisted = PersistedState {
            brightness: profile.brightness,
            colors: profile.colors,
            mode: profile.mode,
            keys: profile.keys,
        };
        self.apply_persisted(&caps, &persisted)?;
        let hw = self.hw.read_state()?;
        self.persist_desired(&caps, &hw)
    }

    pub fn delete_profile(&mut self, name: &str) -> Result<()> {
        let before = self.config.profiles.len();
        self.config.profiles.retain(|p| p.name != name);
        if self.config.profiles.len() == before {
            return Err(Error::invalid(format!("Profile '{name}' not found")));
        }
        let action = format!("profile:{name}");
        self.config.hotkeys.retain(|h| h.action != action);
        self.config.save(&self.config_path)
    }

    pub fn update_settings(&mut self, json: &str) -> Result<()> {
        let upd: SettingsUpdate = serde_json::from_str(json)
            .map_err(|e| Error::invalid(format!("Invalid settings JSON: {e}")))?;
        if let Some(hotkeys) = &upd.hotkeys {
            validate_hotkeys(hotkeys, &self.config.profiles)?;
        }
        if let Some(v) = upd.restore_on_boot {
            self.config.restore_on_boot = v;
        }
        if let Some(v) = upd.restore_on_resume {
            self.config.restore_on_resume = v;
        }
        if let Some(v) = upd.close_to_tray {
            self.config.close_to_tray = v;
        }
        if let Some(hotkeys) = upd.hotkeys {
            self.config.hotkeys = hotkeys;
        }
        if let Some(v) = upd.hotkeys_enabled {
            self.config.hotkeys_enabled = v;
            if !v {
                self.capture = None;
            }
        }
        self.config.save(&self.config_path)
    }

    /// Re-read config from disk (e.g. after manual edits) and reload device state.
    pub fn reload(&mut self) {
        let (config, warnings) = Config::load(&self.config_path);
        self.config = config;
        self.warnings = warnings;
        self.desired = self.config.last_state.clone();
        self.last_brightness = self.config.last_brightness.filter(|v| *v > 0);
        self.boot_restore_pending = false;
    }

    pub fn hotkeys_enabled(&self) -> bool {
        self.config.hotkeys_enabled
    }

    pub fn hotkeys(&self) -> &[HotkeyBinding] {
        &self.config.hotkeys
    }

    pub fn start_capture(&mut self, timeout_secs: u64) -> Result<()> {
        let secs = timeout_secs.clamp(1, 60);
        self.capture = Some(CaptureSession {
            started: Instant::now(),
            timeout: Duration::from_secs(secs),
            result: None,
        });
        Ok(())
    }

    pub fn cancel_capture(&mut self) {
        self.capture = None;
    }

    pub fn poll_capture_json(&mut self) -> String {
        let Some(cap) = &mut self.capture else {
            return serde_json::json!({"done": true, "error": "No key capture in progress"})
                .to_string();
        };
        if let Some(res) = cap.result.take() {
            self.capture = None;
            return serde_json::json!({
                "done": true,
                "key": res.key,
                "modifiers": res.modifiers
            })
            .to_string();
        }
        if cap.started.elapsed() > cap.timeout {
            self.capture = None;
            return serde_json::json!({"done": true, "error": "Timed out waiting for a key"})
                .to_string();
        }
        serde_json::json!({"done": false}).to_string()
    }

    /// Handle a key press from the evdev listener (or tests). `mods` are the
    /// modifiers held at the time of the press.
    pub fn handle_key_press(&mut self, code: u16, mods: &Modifiers) -> KeyPressResult {
        if let Some(cap) = &self.capture {
            if cap.started.elapsed() >= cap.timeout {
                self.capture = None;
            } else {
                let res = CapturedKey {
                    key: name_for_code(code),
                    modifiers: mods.names(),
                };
                if let Some(cap) = &mut self.capture {
                    cap.result = Some(res.clone());
                }
                return KeyPressResult::Captured(res);
            }
        }
        if !self.config.hotkeys_enabled {
            return KeyPressResult::Ignored;
        }
        let Some(binding) = self.config.hotkeys.iter().find(|hk| {
            code_for_name(&hk.key) == Some(code)
                && Modifiers::from_names(&hk.modifiers).ok().as_ref() == Some(mods)
        }) else {
            return KeyPressResult::Ignored;
        };
        let action = binding.action.clone();
        let result = self.run_action(&action);
        KeyPressResult::Action { action, result }
    }

    pub fn run_action(&mut self, action: &str) -> Result<()> {
        match action {
            "toggle" => self.toggle(),
            "brightness_up" => self.brightness_step(1),
            "brightness_down" => self.brightness_step(-1),
            "next_mode" => {
                // Keyboards without firmware effects (e.g. 1-zone RGB Clevo) have
                // no mode list; their Fn lighting key is handled in the kernel,
                // so this hotkey is a silent no-op there.
                let caps = self.hw.capabilities()?;
                if caps.modes.is_empty() {
                    Ok(())
                } else {
                    self.next_mode()
                }
            }
            "off" => self.set_power(false),
            other => {
                if let Some(name) = other.strip_prefix("profile:") {
                    if !self.config.profiles.iter().any(|p| p.name == name) {
                        return Err(Error::invalid(format!("Profile '{name}' not found")));
                    }
                    self.apply_profile(name)
                } else if is_valid_action(other, &self.config.profiles) {
                    Err(Error::invalid(format!(
                        "Action '{other}' is not implemented"
                    )))
                } else {
                    Err(Error::invalid(format!("Unknown hotkey action '{other}'")))
                }
            }
        }
    }
}

/// Helper used by the CLI to decide whether a value is a valid action name.
pub fn action_is_known(action: &str, profiles: &[Profile]) -> bool {
    is_valid_action(action, profiles)
}

/// Load the config file if present without creating an App.
pub fn load_config_warnings(path: &Path) -> Vec<String> {
    Config::load(path).1
}
