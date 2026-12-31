// SPDX-License-Identifier: GPL-2.0-or-later
//! Sysfs hardware backend.
//!
//! Works with the bundled `clevo_cc_*` modules, stock `tuxedo-drivers` and any
//! generic LED class keyboard backlight exposing `*kbd_backlight*` nodes.

use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Clevo firmware lighting modes exposed through `kbd_backlight_mode`.
pub const CLEVO_MODES: &[(u32, &str, &str)] = &[
    (0, "CUSTOM", "Static"),
    (1, "BREATHE", "Breathe"),
    (2, "CYCLE", "Cycle"),
    (3, "DANCE", "Dance"),
    (4, "FLASH", "Flash"),
    (5, "RANDOM_COLOR", "Random Color"),
    (6, "TEMPO", "Tempo"),
    (7, "WAVE", "Wave"),
];

pub fn all_modes() -> Vec<ModeInfo> {
    CLEVO_MODES
        .iter()
        .map(|(id, name, label)| ModeInfo {
            id: *id,
            name: (*name).to_string(),
            label: (*label).to_string(),
        })
        .collect()
}

pub fn mode_info(id: u32) -> ModeInfo {
    match CLEVO_MODES.iter().find(|(mid, _, _)| *mid == id) {
        Some((mid, name, label)) => ModeInfo {
            id: *mid,
            name: (*name).to_string(),
            label: (*label).to_string(),
        },
        None => ModeInfo {
            id,
            name: format!("MODE_{id}"),
            label: format!("Mode {id}"),
        },
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeInfo {
    pub id: u32,
    pub name: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub vendor: String,
    pub model: String,
    pub board: String,
    pub bios: String,
    pub kernel: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendInfo {
    pub kind: String,
    pub driver: String,
    pub driver_module: Option<String>,
    pub leds: Vec<String>,
    pub mode_file: Option<String>,
    pub warnings: Vec<String>,
}

impl BackendInfo {
    pub fn none() -> Self {
        BackendInfo {
            kind: "none".into(),
            driver: "Not detected".into(),
            driver_module: None,
            leds: Vec::new(),
            mode_file: None,
            warnings: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub rgb: bool,
    pub zones: usize,
    pub zone_names: Vec<String>,
    pub brightness_levels: u32,
    pub modes: Vec<ModeInfo>,
    /// True when the keyboard exposes an addressable per-key RGB matrix.
    pub per_key: bool,
    pub matrix_rows: usize,
    pub matrix_cols: usize,
}

impl Capabilities {
    pub fn empty() -> Self {
        Capabilities {
            rgb: false,
            zones: 0,
            zone_names: Vec::new(),
            brightness_levels: 0,
            modes: Vec::new(),
            per_key: false,
            matrix_rows: 0,
            matrix_cols: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HardwareState {
    pub power: bool,
    pub brightness: u32,
    pub colors: Vec<[u8; 3]>,
    pub mode: Option<u32>,
    /// Per-key matrix (rows * cols entries) for per-key controllers.
    pub keys: Option<Vec<[u8; 3]>>,
}

#[derive(Debug, Clone)]
pub struct LedInfo {
    pub name: String,
    pub path: PathBuf,
    pub max_brightness: u32,
    /// `multi_index` tokens, lowercased. Empty for white-only LEDs.
    pub multi_index: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Detected {
    /// RGB zone LEDs when `rgb` is true, otherwise the white backlight LED(s).
    pub leds: Vec<LedInfo>,
    pub rgb: bool,
    pub max_brightness: u32,
    pub mode_file: Option<PathBuf>,
    pub warnings: Vec<String>,
}

pub fn zone_names(zones: usize) -> Vec<String> {
    match zones {
        0 => Vec::new(),
        1 => vec!["Keyboard".to_string()],
        2 => vec!["Left".to_string(), "Right".to_string()],
        3 => vec![
            "Left".to_string(),
            "Center".to_string(),
            "Right".to_string(),
        ],
        n => (1..=n).map(|i| format!("Zone {i}")).collect(),
    }
}

pub fn read_trim(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn read_required(path: &Path) -> Result<String> {
    fs::read_to_string(path)
        .map(|s| s.trim().to_string())
        .map_err(|e| Error::io(path, e))
}

pub fn write_attr(path: &Path, value: &str) -> Result<()> {
    fs::write(path, value).map_err(|e| Error::io(path, e))
}

/// Sort key that puts the base LED (`rgb:kbd_backlight`) before suffixed zones
/// (`rgb:kbd_backlight_1`, `_2`, ...).
fn zone_sort_key(name: &str) -> (String, u32, String) {
    if let Some((base, suffix)) = name.rsplit_once('_') {
        if let Ok(n) = suffix.parse::<u32>() {
            return (base.to_string(), n, name.to_string());
        }
    }
    (name.to_string(), 0, name.to_string())
}

fn parse_intensity(text: &str) -> Vec<u8> {
    text.split_whitespace()
        .filter_map(|v| v.parse::<i64>().ok())
        .map(|v| v.clamp(0, 255) as u8)
        .collect()
}

fn channel_positions(multi_index: &[String]) -> (usize, usize, usize) {
    // Default order is red, green, blue; unknown layouts keep positional order.
    let find = |color: &str, fallback: usize| {
        multi_index
            .iter()
            .position(|c| c.eq_ignore_ascii_case(color))
            .unwrap_or(fallback)
    };
    (find("red", 0), find("green", 1), find("blue", 2))
}

fn color_from_values(values: &[u8], multi_index: &[String]) -> [u8; 3] {
    let (ri, gi, bi) = channel_positions(multi_index);
    let get = |i: usize| values.get(i).copied().unwrap_or(0);
    [get(ri), get(gi), get(bi)]
}

fn values_from_color(rgb: [u8; 3], multi_index: &[String]) -> Vec<u8> {
    let len = multi_index.len().max(3);
    let (ri, gi, bi) = channel_positions(multi_index);
    let mut values = vec![0u8; len];
    if ri < len {
        values[ri] = rgb[0];
    }
    if gi < len {
        values[gi] = rgb[1];
    }
    if bi < len {
        values[bi] = rgb[2];
    }
    values
}

fn detect_driver(root: &Path) -> (String, Option<String>) {
    let candidates: &[(&str, &str, &str)] = &[
        // (driver label, module name, bus kind)
        ("Clevo ACPI", "clevo_cc_acpi", "platform"),
        ("Clevo ACPI", "clevo_acpi", "platform"),
        ("Clevo WMI", "clevo_cc_wmi", "wmi"),
        ("Clevo WMI", "clevo_wmi", "wmi"),
        ("Uniwill WMI", "clevo_cc_uniwill", "wmi"),
        ("Uniwill WMI", "clevo_cc_uniwill_wmi", "wmi"),
        ("Uniwill WMI", "uniwill_wmi", "wmi"),
    ];

    // Prefer a driver that actually has a device bound to it.
    for (label, module, bus) in candidates {
        let dir = root.join("bus").join(bus).join("drivers").join(module);
        if driver_has_device(&dir) {
            return ((*label).to_string(), Some((*module).to_string()));
        }
    }
    // Fall back to loaded module directories (useful with minimal test roots).
    for (label, module, _) in candidates {
        if root.join("module").join(module).is_dir() {
            return ((*label).to_string(), Some((*module).to_string()));
        }
    }
    ("Generic LED class".to_string(), None)
}

fn driver_has_device(dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(name.as_ref(), "module" | "bind" | "unbind" | "uevent") {
            continue;
        }
        if entry.path().is_symlink() {
            return true;
        }
    }
    false
}

fn find_mode_file(root: &Path, leds: &[LedInfo]) -> Option<PathBuf> {
    for led in leds {
        let cand = led.path.join("device").join("kbd_backlight_mode");
        if cand.exists() {
            return Some(fs::canonicalize(&cand).unwrap_or(cand));
        }
    }
    let platform = root.join("devices/platform");
    if let Ok(rd) = fs::read_dir(&platform) {
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for dir in dirs {
            let cand = dir.join("kbd_backlight_mode");
            if cand.exists() {
                return Some(cand);
            }
        }
    }
    None
}

pub fn read_device_info(root: &Path) -> DeviceInfo {
    let dmi = |name: &str| -> String {
        for base in ["class/dmi/id", "devices/virtual/dmi/id"] {
            if let Some(v) = read_trim(&root.join(base).join(name)) {
                if !v.is_empty() {
                    return v;
                }
            }
        }
        "Unknown".to_string()
    };
    let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "Unknown".to_string());
    DeviceInfo {
        vendor: dmi("sys_vendor"),
        model: dmi("product_name"),
        board: dmi("board_name"),
        bios: dmi("bios_version"),
        kernel,
    }
}

/// Scan the sysfs tree for keyboard backlight LEDs and optional Clevo mode file.
pub fn detect(root: &Path) -> Result<Detected> {
    let leds_dir = root.join("class/leds");
    let mut rgb = Vec::new();
    let mut white = Vec::new();
    let mut warnings = Vec::new();

    let rd = fs::read_dir(&leds_dir).map_err(|e| {
        Error::NotFound(format!(
            "No LED class directory at {}: {}",
            leds_dir.display(),
            e
        ))
    })?;

    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.contains("kbd_backlight") {
            continue;
        }
        let path = entry.path();
        let max_brightness = read_trim(&path.join("max_brightness"))
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0);
        if max_brightness == 0 || !path.join("brightness").exists() {
            warnings.push(format!("Ignoring {name}: missing brightness controls"));
            continue;
        }
        let multi_path = path.join("multi_intensity");
        if multi_path.exists() {
            let multi_index: Vec<String> = read_trim(&path.join("multi_index"))
                .map(|s| {
                    s.split_whitespace()
                        .map(|t| t.to_ascii_lowercase())
                        .collect()
                })
                .unwrap_or_else(|| vec!["red".into(), "green".into(), "blue".into()]);
            rgb.push(LedInfo {
                name,
                path,
                max_brightness,
                multi_index,
            });
        } else {
            white.push(LedInfo {
                name,
                path,
                max_brightness,
                multi_index: Vec::new(),
            });
        }
    }

    if !rgb.is_empty() && !white.is_empty() {
        warnings.push(format!(
            "Found {} RGB and {} white kbd_backlight LEDs; using the RGB ones",
            rgb.len(),
            white.len()
        ));
    }

    let (leds, is_rgb) = if !rgb.is_empty() {
        rgb.sort_by_key(|l| zone_sort_key(&l.name));
        (rgb, true)
    } else {
        white.sort_by(|a, b| a.name.cmp(&b.name));
        (white, false)
    };

    if leds.is_empty() {
        return Err(Error::NotFound(
            "No keyboard backlight LEDs found under /sys/class/leds".to_string(),
        ));
    }

    let max_brightness = leds
        .iter()
        .map(|l| l.max_brightness)
        .min()
        .unwrap_or(0)
        .max(1);
    let mode_file = find_mode_file(root, &leds);
    Ok(Detected {
        leds,
        rgb: is_rgb,
        max_brightness,
        mode_file,
        warnings,
    })
}

pub fn capabilities(det: &Detected) -> Capabilities {
    let zones = det.leds.len();
    Capabilities {
        rgb: det.rgb,
        zones,
        zone_names: zone_names(zones),
        brightness_levels: det.max_brightness,
        modes: if det.mode_file.is_some() {
            all_modes()
        } else {
            Vec::new()
        },
        per_key: false,
        matrix_rows: 0,
        matrix_cols: 0,
    }
}

pub fn backend_info(root: &Path, det: Option<&Detected>) -> BackendInfo {
    let (driver, module) = detect_driver(root);
    match det {
        None => BackendInfo::none(),
        Some(d) => BackendInfo {
            kind: "sysfs-leds".into(),
            driver,
            driver_module: module,
            leds: d
                .leds
                .iter()
                .map(|l| l.path.display().to_string())
                .collect(),
            mode_file: d.mode_file.as_ref().map(|p| p.display().to_string()),
            warnings: d.warnings.clone(),
        },
    }
}

pub fn read_state(det: &Detected) -> Result<HardwareState> {
    let first = &det.leds[0];
    let brightness: u32 = read_required(&first.path.join("brightness"))?
        .parse()
        .map_err(|_| Error::invalid(format!("Invalid brightness in {}", first.path.display())))?;
    let mut colors = Vec::new();
    if det.rgb {
        for led in &det.leds {
            let vals = parse_intensity(&read_required(&led.path.join("multi_intensity"))?);
            colors.push(color_from_values(&vals, &led.multi_index));
        }
    }
    let mode = det
        .mode_file
        .as_ref()
        .and_then(|p| read_trim(p).and_then(|v| v.parse::<u32>().ok()));
    Ok(HardwareState {
        power: brightness > 0,
        brightness,
        colors,
        mode,
        keys: None,
    })
}

pub fn write_brightness(det: &Detected, level: u32) -> Result<()> {
    let level = level.min(det.max_brightness);
    let mut last_err = None;
    for led in &det.leds {
        if let Err(e) = write_attr(&led.path.join("brightness"), &format!("{level}\n")) {
            last_err = Some(e);
        }
    }
    match last_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

pub fn write_color(det: &Detected, zone: usize, rgb: [u8; 3]) -> Result<()> {
    if !det.rgb {
        return Err(Error::Invalid(
            "This keyboard has a white-only backlight".into(),
        ));
    }
    let led = det
        .leds
        .get(zone)
        .ok_or_else(|| Error::Invalid(format!("Color zone {zone} does not exist")))?;
    let values = values_from_color(rgb, &led.multi_index);
    let line: Vec<String> = values.iter().map(|v| v.to_string()).collect();
    write_attr(
        &led.path.join("multi_intensity"),
        &format!("{}\n", line.join(" ")),
    )?;
    // Re-assert the current brightness so the new color is pushed to firmware
    // even while the backlight is off, and stays applied with the right level.
    let current = read_trim(&det.leds[0].path.join("brightness"))
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);
    write_brightness(det, current)?;
    Ok(())
}

pub fn write_mode(det: &Detected, mode: u32) -> Result<()> {
    let path = det
        .mode_file
        .as_ref()
        .ok_or_else(|| Error::Invalid("This keyboard does not expose lighting modes".into()))?;
    if !CLEVO_MODES.iter().any(|(id, _, _)| *id == mode) {
        return Err(Error::Invalid(format!(
            "Unknown mode {mode}; valid modes are 0..={}",
            CLEVO_MODES.len() - 1
        )));
    }
    write_attr(path, &format!("{mode}\n"))
}

/// Collect diagnostics used by `clevo-cc-cli doctor` and the GUI System page.
pub fn diagnostics(root: &Path, config_path: &Path) -> serde_json::Value {
    let device = read_device_info(root);
    let detection = detect(root);
    let (det, det_error) = match &detection {
        Ok(d) => (Some(d), None),
        Err(e) => (None, Some(e.to_string())),
    };

    let mut modules = Vec::new();
    let mut drivers = Vec::new();
    if let Ok(rd) = fs::read_dir(root.join("module")) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.contains("clevo") || n.contains("tuxedo") || n.contains("uniwill") {
                modules.push(n);
            }
        }
    }
    modules.sort();
    for bus in ["platform", "wmi"] {
        if let Ok(rd) = fs::read_dir(root.join("bus").join(bus).join("drivers")) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.contains("clevo") || n.contains("tuxedo") || n.contains("uniwill") {
                    let bound = driver_has_device(&e.path());
                    drivers.push(serde_json::json!({ "bus": bus, "driver": n, "bound": bound }));
                }
            }
        }
    }

    let leds = det
        .as_ref()
        .map(|d| {
            d.leds
                .iter()
                .map(|l| {
                    serde_json::json!({
                        "name": l.name,
                        "path": l.path.display().to_string(),
                        "maxBrightness": l.max_brightness,
                        "brightness": read_trim(&l.path.join("brightness")),
                        "multiIndex": l.multi_index,
                        "multiIntensity": read_trim(&l.path.join("multi_intensity")),
                        "rgb": !l.multi_index.is_empty(),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let mut all_kbd_leds = Vec::new();
    if let Ok(rd) = fs::read_dir(root.join("class/leds")) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.contains("kbd") || n.contains("backlight") || n.contains("rgb") {
                all_kbd_leds.push(n);
            }
        }
    }
    all_kbd_leds.sort();

    serde_json::json!({
        "version": crate::VERSION,
        "sysfsRoot": root.display().to_string(),
        "configPath": config_path.display().to_string(),
        "device": device,
        "backend": backend_info(root, det),
        "detected": det.is_some(),
        "error": det_error,
        "modeFile": det.and_then(|d| d.mode_file.as_ref().map(|p| p.display().to_string())),
        "leds": leds,
        "allKeyboardLeds": all_kbd_leds,
        "modules": modules,
        "drivers": drivers,
        "raw": {
            "clevoAcpiPresent": root.join("bus/acpi/devices/CLV0001:00").exists(),
            "clevoAcpiPlatform": root.join("bus/platform/devices/CLV0001:00").exists(),
        }
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::fs;

    pub fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "clevo-cc-test-{}-{}-{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub fn add_led(
        root: &Path,
        name: &str,
        max: u32,
        brightness: u32,
        multi: Option<(&str, &str)>,
    ) {
        let p = root.join("class/leds").join(name);
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join("max_brightness"), format!("{max}\n")).unwrap();
        fs::write(p.join("brightness"), format!("{brightness}\n")).unwrap();
        if let Some((index, values)) = multi {
            fs::write(p.join("multi_index"), format!("{index}\n")).unwrap();
            fs::write(p.join("multi_intensity"), format!("{values}\n")).unwrap();
        }
    }

    #[test]
    fn detects_three_zone_rgb_in_stable_order() {
        let root = temp_root("3zone");
        // Create out of order to prove suffix sorting.
        add_led(
            &root,
            "rgb:kbd_backlight_2",
            10,
            6,
            Some(("red green blue", "10 20 30")),
        );
        add_led(
            &root,
            "rgb:kbd_backlight",
            10,
            6,
            Some(("red green blue", "1 2 3")),
        );
        add_led(
            &root,
            "rgb:kbd_backlight_1",
            10,
            6,
            Some(("red green blue", "4 5 6")),
        );
        add_led(&root, "input4::capslock", 1, 0, None);
        let det = detect(&root).unwrap();
        assert!(det.rgb);
        assert_eq!(det.leds.len(), 3);
        let names: Vec<&str> = det.leds.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "rgb:kbd_backlight",
                "rgb:kbd_backlight_1",
                "rgb:kbd_backlight_2"
            ]
        );
        let caps = capabilities(&det);
        assert_eq!(caps.zone_names, ["Left", "Center", "Right"]);
        assert_eq!(caps.brightness_levels, 10);
        let st = read_state(&det).unwrap();
        assert_eq!(st.colors, vec![[1, 2, 3], [4, 5, 6], [10, 20, 30]]);
        assert_eq!(st.brightness, 6);
        assert!(st.power);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn respects_multi_index_order() {
        let root = temp_root("index");
        add_led(
            &root,
            "rgb:kbd_backlight",
            10,
            5,
            Some(("blue red green", "30 10 20")),
        );
        let det = detect(&root).unwrap();
        let st = read_state(&det).unwrap();
        assert_eq!(st.colors, vec![[10, 20, 30]]);
        write_color(&det, 0, [1, 2, 3]).unwrap();
        let raw = read_trim(&root.join("class/leds/rgb:kbd_backlight/multi_intensity")).unwrap();
        assert_eq!(raw, "3 1 2");
        let st = read_state(&det).unwrap();
        assert_eq!(st.colors, vec![[1, 2, 3]]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn white_keyboard_detection_and_brightness() {
        let root = temp_root("white");
        add_led(&root, "white:kbd_backlight", 2, 1, None);
        let det = detect(&root).unwrap();
        assert!(!det.rgb);
        assert_eq!(det.max_brightness, 2);
        assert_eq!(capabilities(&det).zones, 1);
        assert!(capabilities(&det).modes.is_empty());
        assert!(write_color(&det, 0, [255, 0, 0]).is_err());
        write_brightness(&det, 2).unwrap();
        assert_eq!(read_state(&det).unwrap().brightness, 2);
        write_brightness(&det, 99).unwrap();
        assert_eq!(read_state(&det).unwrap().brightness, 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finds_mode_file_next_to_platform_device() {
        let root = temp_root("mode");
        add_led(
            &root,
            "rgb:kbd_backlight",
            10,
            3,
            Some(("red green blue", "9 9 9")),
        );
        let drv = root.join("devices/platform/clevo_cc");
        fs::create_dir_all(&drv).unwrap();
        fs::write(drv.join("kbd_backlight_mode"), "2\n").unwrap();
        let det = detect(&root).unwrap();
        assert!(det.mode_file.is_some());
        assert_eq!(capabilities(&det).modes.len(), 8);
        assert_eq!(read_state(&det).unwrap().mode, Some(2));
        write_mode(&det, 7).unwrap();
        assert_eq!(read_state(&det).unwrap().mode, Some(7));
        assert!(write_mode(&det, 9).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn no_backlight_returns_not_found() {
        let root = temp_root("none");
        fs::create_dir_all(root.join("class/leds/input0::capslock")).unwrap();
        assert!(detect(&root).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
