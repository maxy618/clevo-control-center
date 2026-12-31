// SPDX-License-Identifier: GPL-2.0-or-later
//! clevo-cc-cli — command line client for the Clevo Control Center daemon.
//!
//! The daemon (`clevo-ccd`) owns hardware access; this CLI is also the bridge
//! used by the Electron GUI (with `--json`).

use clap::{Parser, Subcommand};
use clevo_cc::dbus::ControlCenterProxy;
use clevo_cc::sysfs::CLEVO_MODES;
use serde_json::{json, Value};
use std::io::Write;
use std::time::{Duration, Instant};

const EXIT_UNAVAILABLE: i32 = 69;

#[derive(Parser, Debug)]
#[command(
    name = "clevo-cc-cli",
    version,
    about = "Clevo Control Center command line client"
)]
struct Cli {
    /// Machine-readable JSON output
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Show device, driver and current backlight state
    Status,
    /// Show diagnostics (sysfs, modules, LEDs)
    Doctor,
    /// Turn the backlight on
    On,
    /// Turn the backlight off
    Off,
    /// Toggle the backlight on/off
    Toggle,
    /// Set brightness: absolute level, +, -, up, down, max or min
    Brightness { value: String },
    /// Set zone color: #rrggbb or r,g,b for all zones or a 1-based zone index
    Color {
        color: String,
        #[arg(default_value = "all")]
        zone: String,
    },
    /// Select a lighting effect by id or name
    Mode { value: String },
    /// Cycle to the next lighting effect
    NextMode,
    /// Per-key RGB matrix control (ITE 8291 keyboards)
    Keys {
        #[command(subcommand)]
        cmd: KeysCmd,
    },
    /// Manage lighting profiles
    Profile {
        #[command(subcommand)]
        cmd: ProfileCmd,
    },
    /// Get or update daemon settings (JSON)
    Settings {
        #[command(subcommand)]
        cmd: SettingsCmd,
    },
    /// Global hotkey helpers
    Hotkeys {
        #[command(subcommand)]
        cmd: HotkeysCmd,
    },
    /// Poll state and print whenever it changes
    Watch {
        #[arg(long, default_value_t = 800)]
        interval: u64,
    },
    /// Reload configuration from disk
    Reload,
}

#[derive(Subcommand, Debug)]
enum ProfileCmd {
    List,
    Save { name: String },
    Apply { name: String },
    Delete { name: String },
}

#[derive(Subcommand, Debug)]
enum SettingsCmd {
    Get,
    Set {
        #[arg(value_name = "JSON")]
        payload: String,
    },
}

#[derive(Subcommand, Debug)]
enum KeysCmd {
    /// Paint one key (row and column are 1-based)
    Set { color: String, row: u32, col: u32 },
    /// Fill the whole per-key matrix with one color
    Fill { color: String },
    /// Replace the whole matrix from a JSON array of [r,g,b] (rows*cols entries)
    Matrix {
        #[arg(value_name = "JSON")]
        payload: String,
    },
}

#[derive(Subcommand, Debug)]
enum HotkeysCmd {
    /// Capture the next key combination (press keys on the keyboard)
    Capture,
    /// Cancel an in-progress key capture
    Cancel,
}

enum CliError {
    Unavailable(String),
    Other(String),
}

impl From<String> for CliError {
    fn from(s: String) -> Self {
        CliError::Other(s)
    }
}

fn friendly_zbus(e: zbus::Error) -> CliError {
    let full = e.to_string();
    if full.contains("ServiceUnknown")
        || full.contains("NameHasNoOwner")
        || full.contains("Spawn.")
        || full.contains("NoServer")
    {
        return CliError::Unavailable(full);
    }
    match &e {
        zbus::Error::MethodError(_, detail, _) => CliError::Other(detail.clone().unwrap_or(full)),
        zbus::Error::InputOutput(_) | zbus::Error::InterfaceNotFound => CliError::Unavailable(full),
        _ => CliError::Other(full),
    }
}

async fn connect() -> Result<ControlCenterProxy<'static>, CliError> {
    let conn = zbus::Connection::system()
        .await
        .map_err(|e| CliError::Unavailable(format!("Cannot connect to the system D-Bus: {e}")))?;
    ControlCenterProxy::new(&conn).await.map_err(friendly_zbus)
}

fn unavailable_hint(msg: &str) -> String {
    format!(
        "Cannot reach the Clevo Control Center daemon (clevo-ccd): {msg}\nIs the service running? Try: sudo systemctl start clevo-ccd\nIf the driver is not installed, run scripts/install.sh from the repository."
    )
}

fn parse_state(text: &str) -> Result<Value, CliError> {
    serde_json::from_str(text)
        .map_err(|e| CliError::Other(format!("Invalid state from daemon: {e}")))
}

fn hex_color(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

fn state_color(v: &Value) -> Option<[u8; 3]> {
    let arr = v.as_array()?;
    if arr.len() < 3 {
        return None;
    }
    Some([
        arr[0].as_u64()? as u8,
        arr[1].as_u64()? as u8,
        arr[2].as_u64()? as u8,
    ])
}

fn human_status(v: &Value) -> String {
    let mut out = String::new();
    let d = &v["device"];
    out.push_str(&format!(
        "Device:   {} {} (BIOS {}, board {})\n",
        d["vendor"].as_str().unwrap_or("Unknown"),
        d["model"].as_str().unwrap_or("Unknown"),
        d["bios"].as_str().unwrap_or("Unknown"),
        d["board"].as_str().unwrap_or("Unknown"),
    ));
    let b = &v["backend"];
    out.push_str(&format!(
        "Driver:   {}{}\n",
        b["driver"].as_str().unwrap_or("Unknown"),
        b["driverModule"]
            .as_str()
            .map(|m| format!(" ({m})"))
            .unwrap_or_default()
    ));
    if v["driverReady"].as_bool() != Some(true) {
        out.push_str(&format!(
            "Status:   not ready — {}\n",
            v["error"]
                .as_str()
                .unwrap_or("no keyboard backlight detected")
        ));
    } else {
        let st = &v["state"];
        let caps = &v["capabilities"];
        let power = st["power"].as_bool().unwrap_or(false);
        out.push_str(&format!(
            "Backlight: {} at {}/{}\n",
            if power { "ON" } else { "OFF" },
            st["brightness"].as_u64().unwrap_or(0),
            caps["brightnessLevels"].as_u64().unwrap_or(0)
        ));
        let zones = caps["zones"].as_u64().unwrap_or(0);
        if caps["perKey"].as_bool() == Some(true) {
            out.push_str(&format!(
                "Keyboard: per-key RGB ({}x{} matrix)\n",
                caps["matrixRows"].as_u64().unwrap_or(0),
                caps["matrixCols"].as_u64().unwrap_or(0)
            ));
        } else if caps["rgb"].as_bool() == Some(true) {
            out.push_str(&format!("Keyboard: {} zone RGB\n", zones));
            let names: Vec<String> = caps["zoneNames"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let colors: Vec<String> = st["colors"]
                .as_array()
                .map(|a| a.iter().filter_map(state_color).map(hex_color).collect())
                .unwrap_or_default();
            let parts: Vec<String> = names
                .iter()
                .zip(colors.iter().chain(std::iter::repeat(&String::new())))
                .map(|(n, c)| format!("{n} {c}"))
                .collect();
            out.push_str(&format!("Colors:   {}\n", parts.join(" | ")));
        } else {
            out.push_str("Keyboard: white backlight\n");
        }
        if let Some(mode) = st["mode"].as_u64() {
            out.push_str(&format!(
                "Effect:   {} ({})\n",
                st["modeName"].as_str().unwrap_or("Unknown"),
                mode
            ));
        }
        let profiles = v["profiles"].as_array().map(|a| a.len()).unwrap_or(0);
        out.push_str(&format!("Profiles: {profiles}\n"));
    }
    if let Some(warnings) = b["warnings"].as_array() {
        for w in warnings {
            if let Some(w) = w.as_str() {
                out.push_str(&format!("Warning:  {w}\n"));
            }
        }
    }
    out.trim_end().to_string()
}

fn human_doctor(v: &Value) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Clevo Control Center diagnostics (backend {}, daemon {})\n",
        v["version"].as_str().unwrap_or("?"),
        v["daemon"]["version"].as_str().unwrap_or("?")
    ));
    let d = &v["device"];
    out.push_str(&format!(
        "Device:   {} {} | board {} | BIOS {}\nKernel:   {}\n",
        d["vendor"].as_str().unwrap_or("?"),
        d["model"].as_str().unwrap_or("?"),
        d["board"].as_str().unwrap_or("?"),
        d["bios"].as_str().unwrap_or("?"),
        d["kernel"].as_str().unwrap_or("?"),
    ));
    out.push_str(&format!(
        "Driver:   {}{}\n",
        v["backend"]["driver"].as_str().unwrap_or("?"),
        v["backend"]["driverModule"]
            .as_str()
            .map(|m| format!(" ({m})"))
            .unwrap_or_default()
    ));
    out.push_str(&format!(
        "Detected: {}\n",
        if v["detected"].as_bool() == Some(true) {
            "yes"
        } else {
            "no"
        }
    ));
    if let Some(err) = v["error"].as_str() {
        out.push_str(&format!("Error:    {err}\n"));
    }
    if let Some(leds) = v["leds"].as_array() {
        for led in leds {
            out.push_str(&format!(
                "LED:      {} | brightness {} / {} | multi_intensity {} | rgb={}\n",
                led["path"].as_str().unwrap_or("?"),
                led["brightness"].as_str().unwrap_or("?"),
                led["maxBrightness"].as_u64().unwrap_or(0),
                led["multiIntensity"].as_str().unwrap_or("-"),
                led["rgb"].as_bool().unwrap_or(false),
            ));
        }
    }
    if let Some(mode) = v["modeFile"].as_str() {
        out.push_str(&format!("ModeFile: {mode}\n"));
    }
    if let Some(ite) = v.get("ite") {
        out.push_str(&format!(
            "ITE 8291: {} | firmware {} | {}x{} matrix | mode {} | brightness {}/50\n",
            ite["hidraw"].as_str().unwrap_or("?"),
            ite["firmware"].as_str().unwrap_or("unknown"),
            ite["rows"].as_u64().unwrap_or(0),
            ite["cols"].as_u64().unwrap_or(0),
            ite["mode"].as_u64().unwrap_or(0),
            ite["brightness"].as_u64().unwrap_or(0),
        ));
    }
    if let Some(mods) = v["modules"].as_array() {
        let names: Vec<&str> = mods.iter().filter_map(|m| m.as_str()).collect();
        out.push_str(&format!(
            "Modules:  {}\n",
            if names.is_empty() {
                "-".into()
            } else {
                names.join(", ")
            }
        ));
    }
    if let Some(drivers) = v["drivers"].as_array() {
        for drv in drivers {
            out.push_str(&format!(
                "BusDrv:   {}:{} bound={}\n",
                drv["bus"].as_str().unwrap_or("?"),
                drv["driver"].as_str().unwrap_or("?"),
                drv["bound"].as_bool().unwrap_or(false)
            ));
        }
    }
    if let Some(leds) = v["allKeyboardLeds"].as_array() {
        let names: Vec<&str> = leds.iter().filter_map(|m| m.as_str()).collect();
        if !names.is_empty() {
            out.push_str(&format!("All kbd LEDs: {}\n", names.join(", ")));
        }
    }
    if let Some(warnings) = v["daemon"]["warnings"].as_array() {
        for w in warnings {
            if let Some(w) = w.as_str() {
                out.push_str(&format!("Warning:  {w}\n"));
            }
        }
    }
    out.trim_end().to_string()
}

fn parse_color(s: &str) -> Result<[u8; 3], String> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix('#') {
        if hex.len() == 6 {
            let r =
                u8::from_str_radix(&hex[0..2], 16).map_err(|_| "Invalid hex color".to_string())?;
            let g =
                u8::from_str_radix(&hex[2..4], 16).map_err(|_| "Invalid hex color".to_string())?;
            let b =
                u8::from_str_radix(&hex[4..6], 16).map_err(|_| "Invalid hex color".to_string())?;
            return Ok([r, g, b]);
        }
        return Err(format!("Invalid hex color '{s}', expected #rrggbb"));
    }
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() == 3 {
        let mut rgb = [0u8; 3];
        for (i, p) in parts.iter().enumerate() {
            rgb[i] = p
                .trim()
                .parse::<u8>()
                .map_err(|_| format!("Invalid RGB component '{p}', expected 0-255"))?;
        }
        return Ok(rgb);
    }
    Err(format!("Invalid color '{s}', expected #rrggbb or r,g,b"))
}

fn parse_mode(s: &str) -> Result<u32, String> {
    if let Ok(id) = s.parse::<u32>() {
        if CLEVO_MODES.iter().any(|(mid, _, _)| *mid == id) {
            return Ok(id);
        }
        return Err(format!("Unknown mode id {id}; valid ids are 0..=7"));
    }
    let norm = s.trim().to_ascii_uppercase().replace(['-', ' '], "_");
    for (id, name, _) in CLEVO_MODES {
        if *name == norm {
            return Ok(*id);
        }
    }
    match norm.as_str() {
        "STATIC" | "CUSTOM_COLOR" => Ok(0),
        "RANDOM" => Ok(5),
        _ => {
            let names: Vec<String> = CLEVO_MODES
                .iter()
                .map(|(id, name, _)| format!("{id}={name}"))
                .collect();
            Err(format!(
                "Unknown mode '{s}'; available: {}",
                names.join(", ")
            ))
        }
    }
}

/// Resolve an effect id or name against the modes exposed by the active backend.
fn resolve_mode(state: &Value, input: &str) -> Result<u32, String> {
    if let Some(modes) = state["capabilities"]["modes"].as_array() {
        let raw = input.trim();
        if let Ok(id) = raw.parse::<u32>() {
            if modes.iter().any(|m| m["id"].as_u64() == Some(id as u64)) {
                return Ok(id);
            }
        }
        let norm = raw.to_ascii_uppercase().replace(['-', ' '], "_");
        for m in modes {
            let name = m["name"].as_str().unwrap_or("").to_ascii_uppercase();
            let label = m["label"]
                .as_str()
                .unwrap_or("")
                .to_ascii_uppercase()
                .replace(' ', "_");
            let id = m["id"].as_u64().unwrap_or(0) as u32;
            if name == norm || label == norm || (id == 0 && (norm == "STATIC" || norm == "CUSTOM"))
            {
                return Ok(id);
            }
        }
        let list: Vec<String> = modes
            .iter()
            .map(|m| {
                format!(
                    "{}={}",
                    m["id"].as_u64().unwrap_or(0),
                    m["name"].as_str().unwrap_or("?")
                )
            })
            .collect();
        return Err(format!(
            "Unknown mode '{input}'; available: {}",
            list.join(", ")
        ));
    }
    parse_mode(input)
}

fn print_json_pretty(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

fn action_ok(json: bool, message: &str) {
    if json {
        println!("{}", json!({"ok": true, "message": message}));
    } else {
        println!("{message}");
    }
}

async fn run(cli: Cli) -> Result<(), CliError> {
    let json_out = cli.json;
    // Watch does its own polling, everything else uses one proxy.
    if let Cmd::Watch { interval } = &cli.cmd {
        let proxy = connect().await?;
        let mut last = String::new();
        loop {
            let state = proxy.get_state().await.map_err(friendly_zbus)?;
            if state != last {
                if json_out {
                    let compact =
                        serde_json::to_string(&parse_state(&state)?).unwrap_or(state.clone());
                    println!("{compact}");
                } else {
                    println!("{}", human_status(&parse_state(&state)?));
                    println!();
                }
                let _ = std::io::stdout().flush();
                last = state;
            }
            tokio::time::sleep(Duration::from_millis((*interval).max(100))).await;
        }
    }

    let proxy = connect().await?;
    match cli.cmd {
        Cmd::Watch { .. } => unreachable!(),
        Cmd::Status => {
            let state = proxy.get_state().await.map_err(friendly_zbus)?;
            let v = parse_state(&state)?;
            if json_out {
                print_json_pretty(&v);
            } else {
                println!("{}", human_status(&v));
            }
        }
        Cmd::Doctor => {
            let diag = proxy.get_diagnostics().await.map_err(friendly_zbus)?;
            let v: Value = serde_json::from_str(&diag)
                .map_err(|e| CliError::Other(format!("Invalid diagnostics JSON: {e}")))?;
            if json_out {
                print_json_pretty(&v);
            } else {
                println!("{}", human_doctor(&v));
            }
        }
        Cmd::On => {
            proxy.set_power(true).await.map_err(friendly_zbus)?;
            action_ok(json_out, "Backlight on");
        }
        Cmd::Off => {
            proxy.set_power(false).await.map_err(friendly_zbus)?;
            action_ok(json_out, "Backlight off");
        }
        Cmd::Toggle => {
            proxy.toggle_power().await.map_err(friendly_zbus)?;
            action_ok(json_out, "Toggled backlight");
        }
        Cmd::Brightness { value } => {
            let state = proxy.get_state().await.map_err(friendly_zbus)?;
            let v = parse_state(&state)?;
            if v["driverReady"].as_bool() != Some(true) {
                return Err(CliError::Other(
                    v["error"]
                        .as_str()
                        .unwrap_or("Keyboard backlight not available")
                        .to_string(),
                ));
            }
            let max = v["capabilities"]["brightnessLevels"]
                .as_i64()
                .unwrap_or(10)
                .max(1);
            let cur = v["state"]["brightness"].as_i64().unwrap_or(0);
            let last = v["state"]["lastBrightness"]
                .as_i64()
                .unwrap_or(max)
                .clamp(1, max);
            let token = value.trim().to_ascii_lowercase();
            let step = if max > 20 { (max / 10).max(1) } else { 1 };
            let target = match token.as_str() {
                "+" | "up" => {
                    if cur <= 0 {
                        last
                    } else {
                        (cur + step).min(max)
                    }
                }
                "-" | "down" => (cur - step).max(0),
                "max" => max,
                "min" => 0,
                other => other
                    .parse::<i64>()
                    .map_err(|_| {
                        format!(
                            "Invalid brightness '{value}' (use number, +, -, up, down, max, min)"
                        )
                    })?
                    .clamp(0, max),
            };
            proxy
                .set_brightness(target as u32)
                .await
                .map_err(friendly_zbus)?;
            action_ok(json_out, &format!("Brightness set to {target}/{max}"));
        }
        Cmd::Color { color, zone } => {
            let rgb = parse_color(&color)?;
            let state = proxy.get_state().await.map_err(friendly_zbus)?;
            let v = parse_state(&state)?;
            if v["driverReady"].as_bool() != Some(true) {
                return Err(CliError::Other(
                    v["error"]
                        .as_str()
                        .unwrap_or("Keyboard backlight not available")
                        .to_string(),
                ));
            }
            if v["capabilities"]["rgb"].as_bool() != Some(true) {
                return Err(CliError::Other(
                    "This keyboard has a white-only backlight".into(),
                ));
            }
            let zones = v["capabilities"]["zones"].as_u64().unwrap_or(0);
            let indices: Vec<u32> = if zone.eq_ignore_ascii_case("all") {
                (0..zones as u32).collect()
            } else {
                let n: u32 = zone
                    .parse()
                    .map_err(|_| format!("Invalid zone '{zone}' (use 1..={zones} or all)"))?;
                if n == 0 || n as u64 > zones {
                    return Err(CliError::Other(format!(
                        "Zone {n} out of range (1..={zones})"
                    )));
                }
                vec![n - 1]
            };
            for idx in &indices {
                proxy
                    .set_zone_color(*idx, rgb[0], rgb[1], rgb[2])
                    .await
                    .map_err(friendly_zbus)?;
            }
            action_ok(
                json_out,
                &format!(
                    "Color {} applied to {} zone(s)",
                    hex_color(rgb),
                    indices.len()
                ),
            );
        }
        Cmd::Mode { value } => {
            let state = proxy.get_state().await.map_err(friendly_zbus)?;
            let v = parse_state(&state)?;
            let mode = resolve_mode(&v, &value)?;
            proxy.set_mode(mode as i32).await.map_err(friendly_zbus)?;
            action_ok(json_out, &format!("Mode set to {mode}"));
        }
        Cmd::NextMode => {
            proxy.next_mode().await.map_err(friendly_zbus)?;
            action_ok(json_out, "Switched to next lighting mode");
        }
        Cmd::Keys { cmd } => {
            let state = proxy.get_state().await.map_err(friendly_zbus)?;
            let v = parse_state(&state)?;
            if v["capabilities"]["perKey"].as_bool() != Some(true) {
                return Err(CliError::Other(
                    "This keyboard does not expose a per-key RGB matrix".into(),
                ));
            }
            let rows = v["capabilities"]["matrixRows"].as_u64().unwrap_or(0);
            let cols = v["capabilities"]["matrixCols"].as_u64().unwrap_or(0);
            match cmd {
                KeysCmd::Set { color, row, col } => {
                    let rgb = parse_color(&color)?;
                    if row == 0 || col == 0 || row as u64 > rows || col as u64 > cols {
                        return Err(CliError::Other(format!(
                            "Key index out of range: row 1..={rows}, column 1..={cols}"
                        )));
                    }
                    proxy
                        .set_key_color(row - 1, col - 1, rgb[0], rgb[1], rgb[2])
                        .await
                        .map_err(friendly_zbus)?;
                    action_ok(
                        json_out,
                        &format!("Key ({row},{col}) set to {}", hex_color(rgb)),
                    );
                }
                KeysCmd::Fill { color } => {
                    let rgb = parse_color(&color)?;
                    proxy
                        .set_zone_color(0, rgb[0], rgb[1], rgb[2])
                        .await
                        .map_err(friendly_zbus)?;
                    action_ok(
                        json_out,
                        &format!("All {} keys set to {}", rows * cols, hex_color(rgb)),
                    );
                }
                KeysCmd::Matrix { payload: json } => {
                    let payload = if json.trim() == "-" {
                        let mut buf = String::new();
                        std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf)
                            .map_err(|e| format!("Failed to read matrix JSON from stdin: {e}"))?;
                        buf
                    } else {
                        json
                    };
                    let matrix: Vec<[u8; 3]> = serde_json::from_str(&payload)
                        .map_err(|e| format!("Invalid key matrix JSON: {e}"))?;
                    proxy
                        .set_key_matrix(&payload)
                        .await
                        .map_err(friendly_zbus)?;
                    action_ok(
                        json_out,
                        &format!("Key matrix applied ({} keys)", matrix.len()),
                    );
                }
            }
        }
        Cmd::Profile { cmd } => match cmd {
            ProfileCmd::List => {
                let state = proxy.get_state().await.map_err(friendly_zbus)?;
                let v = parse_state(&state)?;
                let profiles = v["profiles"].clone();
                if json_out {
                    print_json_pretty(&profiles);
                } else if let Some(arr) = profiles.as_array() {
                    if arr.is_empty() {
                        println!("No saved profiles");
                    }
                    for p in arr {
                        let effect = p["modeName"].as_str().unwrap_or("no effect");
                        println!(
                            "{:<24} brightness {}/{} | {}",
                            p["name"].as_str().unwrap_or("?"),
                            p["brightness"].as_u64().unwrap_or(0),
                            v["capabilities"]["brightnessLevels"].as_u64().unwrap_or(0),
                            effect
                        );
                    }
                }
            }
            ProfileCmd::Save { name } => {
                proxy.save_profile(&name).await.map_err(friendly_zbus)?;
                action_ok(json_out, &format!("Profile '{name}' saved"));
            }
            ProfileCmd::Apply { name } => {
                proxy.apply_profile(&name).await.map_err(friendly_zbus)?;
                action_ok(json_out, &format!("Profile '{name}' applied"));
            }
            ProfileCmd::Delete { name } => {
                proxy.delete_profile(&name).await.map_err(friendly_zbus)?;
                action_ok(json_out, &format!("Profile '{name}' deleted"));
            }
        },
        Cmd::Settings { cmd } => match cmd {
            SettingsCmd::Get => {
                let state = proxy.get_state().await.map_err(friendly_zbus)?;
                let v = parse_state(&state)?;
                let settings = v["settings"].clone();
                print_json_pretty(&settings);
            }
            SettingsCmd::Set { payload: json } => {
                let payload = if json.trim() == "-" {
                    let mut buf = String::new();
                    std::io::Read::read_to_string(&mut std::io::stdin(), &mut buf)
                        .map_err(|e| format!("Failed to read settings JSON from stdin: {e}"))?;
                    buf
                } else {
                    json
                };
                // Validate locally as JSON for a clearer error message.
                serde_json::from_str::<Value>(&payload)
                    .map_err(|e| format!("Invalid settings JSON: {e}"))?;
                proxy.set_settings(&payload).await.map_err(friendly_zbus)?;
                action_ok(json_out, "Settings updated");
            }
        },
        Cmd::Hotkeys { cmd } => match cmd {
            HotkeysCmd::Cancel => {
                proxy.cancel_capture().await.map_err(friendly_zbus)?;
                action_ok(json_out, "Hotkey capture cancelled");
            }
            HotkeysCmd::Capture => {
                proxy.start_capture(10).await.map_err(friendly_zbus)?;
                let started = Instant::now();
                loop {
                    let raw = proxy.poll_capture().await.map_err(friendly_zbus)?;
                    let v: Value = serde_json::from_str(&raw)
                        .map_err(|e| CliError::Other(format!("Invalid capture response: {e}")))?;
                    if v["done"].as_bool() == Some(true) {
                        if let Some(err) = v["error"].as_str() {
                            return Err(CliError::Other(err.to_string()));
                        }
                        let key = v["key"].as_str().unwrap_or("?").to_string();
                        let mods: Vec<String> = v["modifiers"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter_map(|m| m.as_str().map(String::from))
                                    .collect()
                            })
                            .unwrap_or_default();
                        if json_out {
                            println!("{}", json!({"key": key, "modifiers": mods}));
                        } else {
                            let mut parts: Vec<String> = mods
                                .iter()
                                .map(|m| {
                                    let mut c = m.chars();
                                    match c.next() {
                                        Some(first) => {
                                            first.to_uppercase().collect::<String>() + c.as_str()
                                        }
                                        None => String::new(),
                                    }
                                })
                                .collect();
                            parts.push(key);
                            println!("{}", parts.join(" + "));
                        }
                        return Ok(());
                    }
                    if started.elapsed() > Duration::from_secs(12) {
                        return Err(CliError::Other("Timed out waiting for a key".into()));
                    }
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
            }
        },
        Cmd::Reload => {
            proxy.reload().await.map_err(friendly_zbus)?;
            action_ok(json_out, "Configuration reloaded");
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => {}
        Err(CliError::Unavailable(msg)) => {
            eprintln!("{}", unavailable_hint(&msg));
            std::process::exit(EXIT_UNAVAILABLE);
        }
        Err(CliError::Other(msg)) => {
            eprintln!("Error: {msg}");
            std::process::exit(1);
        }
    }
}
