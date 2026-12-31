// SPDX-License-Identifier: GPL-2.0-or-later
//! End-to-end test: private D-Bus bus -> clevo-ccd -> clevo-cc-cli.
//! Skipped automatically when dbus-daemon is not installed.

mod common;

use common::Fixture;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct KillOnDrop(Child);
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn private_bus() -> Option<(KillOnDrop, String)> {
    let mut child = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let addr = line.trim().to_string();
    if addr.is_empty() {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    Some((KillOnDrop(child), addr))
}

fn cli(addr: &str, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_clevo-cc-cli"))
        .args(args)
        .env("DBUS_SYSTEM_BUS_ADDRESS", addr)
        .output()
        .expect("run cli")
}

#[test]
fn daemon_and_cli_roundtrip_over_private_bus() {
    let Some((bus, addr)) = private_bus() else {
        eprintln!("dbus-daemon not available; skipping D-Bus roundtrip test");
        return;
    };

    let f = Fixture::new("dbus-e2e");
    f.add_rgb(3, 10, 6, &[[0, 100, 200], [50, 100, 200], [100, 100, 200]]);
    f.add_mode_file(0);
    f.add_bound_driver("platform", "clevo_cc_acpi");

    let daemon = Command::new(env!("CARGO_BIN_EXE_clevo-ccd"))
        .args([
            "--sysfs-root",
            f.root.to_str().unwrap(),
            "--config",
            f.config.to_str().unwrap(),
            "--no-evdev",
        ])
        .env("DBUS_SYSTEM_BUS_ADDRESS", &addr)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn daemon");
    let _daemon = KillOnDrop(daemon);

    // Wait until the CLI can reach the daemon.
    let start = Instant::now();
    let mut status_out = None;
    while start.elapsed() < Duration::from_secs(5) {
        let out = cli(&addr, &["--json", "status"]);
        if out.status.success() {
            status_out = Some(out);
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let out = status_out.expect("daemon did not become reachable");
    let state: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(state["driverReady"], true);
    assert_eq!(state["backend"]["driver"], "Clevo ACPI");
    assert_eq!(state["state"]["brightness"], 6);
    assert_eq!(state["capabilities"]["zones"], 3);

    // Toggle off and check the fake sysfs.
    let out = cli(&addr, &["toggle"]);
    assert!(
        out.status.success(),
        "toggle failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(f.read("class/leds/rgb:kbd_backlight/brightness"), "0");
    let state: Value = {
        let o = cli(&addr, &["--json", "status"]);
        assert!(o.status.success());
        serde_json::from_slice(&o.stdout).unwrap()
    };
    assert_eq!(state["state"]["power"], false);
    assert_eq!(state["state"]["lastBrightness"], 6);

    // Color one zone, select an effect, check firmware-facing files.
    let out = cli(&addr, &["color", "#ff0080", "2"]);
    assert!(
        out.status.success(),
        "color failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        f.read("class/leds/rgb:kbd_backlight_1/multi_intensity"),
        "255 0 128"
    );
    // Choosing a color auto-powered the keyboard on at the remembered level.
    let state_powered: Value = {
        let o = cli(&addr, &["--json", "status"]);
        serde_json::from_slice(&o.stdout).unwrap()
    };
    assert_eq!(state_powered["state"]["power"], true);
    let out = cli(&addr, &["mode", "wave"]);
    assert!(
        out.status.success(),
        "mode failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(f.read("devices/platform/clevo_cc/kbd_backlight_mode"), "7");
    let out = cli(&addr, &["color", "1,2,3", "1"]);
    assert!(
        out.status.success(),
        "color failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(f.read("devices/platform/clevo_cc/kbd_backlight_mode"), "0");
    assert_eq!(
        f.read("class/leds/rgb:kbd_backlight/multi_intensity"),
        "1 2 3"
    );

    // Profiles persist in the config file and via the daemon.
    let out = cli(&addr, &["profile", "save", "Aurora"]);
    assert!(
        out.status.success(),
        "save failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = cli(&addr, &["--json", "profile", "list"]);
    assert!(out.status.success());
    let profiles: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(profiles[0]["name"], "Aurora");
    let out = cli(&addr, &["brightness", "2"]);
    assert!(out.status.success());
    let out = cli(&addr, &["profile", "apply", "Aurora"]);
    assert!(
        out.status.success(),
        "apply failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let state: Value = {
        let o = cli(&addr, &["--json", "status"]);
        serde_json::from_slice(&o.stdout).unwrap()
    };
    assert_eq!(state["state"]["brightness"], 6);
    assert_eq!(state["state"]["colors"][0], serde_json::json!([1, 2, 3]));

    // Settings update and validation through D-Bus.
    let out = cli(&addr, &["settings", "set", r#"{"closeToTray":true}"#]);
    assert!(
        out.status.success(),
        "settings failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = cli(
        &addr,
        &[
            "settings",
            "set",
            r#"{"hotkeys":[{"action":"toggle","key":"BAD","modifiers":[]}]}"#,
        ],
    );
    assert!(!out.status.success());
    let state: Value = {
        let o = cli(&addr, &["--json", "status"]);
        serde_json::from_slice(&o.stdout).unwrap()
    };
    assert_eq!(state["settings"]["closeToTray"], true);
    assert_eq!(state["settings"]["hotkeys"].as_array().unwrap().len(), 4);

    // Doctor returns structured diagnostics.
    let out = cli(&addr, &["--json", "doctor"]);
    assert!(out.status.success());
    let diag: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(diag["detected"], true);
    assert_eq!(diag["device"]["model"], "L15C");

    // Stop the daemon and verify the CLI reports exit code 69.
    drop(_daemon);
    std::thread::sleep(Duration::from_millis(200));
    let out = cli(&addr, &["status"]);
    assert_eq!(
        out.status.code(),
        Some(69),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    drop(bus);
}

#[test]
fn cli_reports_unavailable_daemon_with_exit_69() {
    let Some((bus, addr)) = private_bus() else {
        return;
    };
    // Nobody owns the name on this private bus.
    let out = cli(&addr, &["status"]);
    assert_eq!(out.status.code(), Some(69));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("Cannot reach"), "stderr: {err}");
    drop(bus);
}
