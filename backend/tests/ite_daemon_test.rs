// SPDX-License-Identifier: GPL-2.0-or-later
//! End-to-end test of the ITE 8291 per-key backend using the mock transport
//! (`CLEVO_CC_FAKE_ITE=1`) over a private D-Bus bus.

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

fn state(addr: &str) -> Value {
    let out = cli(addr, &["--json", "status"]);
    assert!(
        out.status.success(),
        "status failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn fake_ite_per_key_roundtrip() {
    let Some((bus, addr)) = private_bus() else {
        eprintln!("dbus-daemon not available; skipping ITE D-Bus test");
        return;
    };
    let f = Fixture::new("ite-e2e");
    let daemon = Command::new(env!("CARGO_BIN_EXE_clevo-ccd"))
        .args([
            "--sysfs-root",
            f.root.to_str().unwrap(),
            "--config",
            f.config.to_str().unwrap(),
            "--no-evdev",
        ])
        .env("DBUS_SYSTEM_BUS_ADDRESS", &addr)
        .env("CLEVO_CC_FAKE_ITE", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn daemon");
    let _daemon = KillOnDrop(daemon);

    let start = Instant::now();
    let mut first = None;
    while start.elapsed() < Duration::from_secs(5) {
        let out = cli(&addr, &["--json", "status"]);
        if out.status.success() {
            first = Some(out);
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let out = first.expect("daemon did not start");
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["driverReady"], true);
    assert_eq!(v["backend"]["kind"], "ite8291");
    assert_eq!(v["capabilities"]["perKey"], true);
    assert_eq!(v["capabilities"]["matrixRows"], 6);
    assert_eq!(v["capabilities"]["matrixCols"], 21);
    assert_eq!(v["capabilities"]["brightnessLevels"], 50);
    assert_eq!(v["capabilities"]["modes"].as_array().unwrap().len(), 10);
    assert_eq!(v["state"]["keys"].as_array().unwrap().len(), 126);
    assert_eq!(v["state"]["mode"], 0);
    assert_eq!(v["state"]["modeName"], "Per-Key");

    // Paint one key: row 2, column 3 (1-based) -> index 1 * 21 + 2 = 23.
    let out = cli(&addr, &["keys", "set", "#ff0000", "2", "3"]);
    assert!(
        out.status.success(),
        "keys set failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = state(&addr);
    assert_eq!(v["state"]["keys"][23], serde_json::json!([255, 0, 0]));
    assert_eq!(v["state"]["keys"][0], serde_json::json!([0, 0, 0]));

    // Out-of-range key is rejected.
    let out = cli(&addr, &["keys", "set", "#ff0000", "7", "1"]);
    assert!(!out.status.success());

    // Whole matrix replace.
    let matrix = vec![[1u8, 2, 3]; 126];
    let json = serde_json::to_string(&matrix).unwrap();
    let out = cli(&addr, &["--json", "keys", "matrix", &json]);
    assert!(
        out.status.success(),
        "keys matrix failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = state(&addr);
    assert_eq!(v["state"]["keys"][0], serde_json::json!([1, 2, 3]));
    assert_eq!(v["state"]["keys"][125], serde_json::json!([1, 2, 3]));

    let bad = serde_json::to_string(&vec![[0u8, 0, 0]; 3]).unwrap();
    let out = cli(&addr, &["keys", "matrix", &bad]);
    assert!(!out.status.success());

    // Fill all keys with one color (also updates the single zone color).
    let out = cli(&addr, &["keys", "fill", "#00ff00"]);
    assert!(
        out.status.success(),
        "keys fill failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = state(&addr);
    assert_eq!(v["state"]["keys"][42], serde_json::json!([0, 255, 0]));
    assert_eq!(v["state"]["colors"][0], serde_json::json!([0, 255, 0]));

    // ITE firmware effects by name and id.
    let out = cli(&addr, &["mode", "aurora"]);
    assert!(
        out.status.success(),
        "mode aurora failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = state(&addr);
    assert_eq!(v["state"]["mode"], 14);
    assert_eq!(v["state"]["modeName"], "Aurora");
    let out = cli(&addr, &["mode", "rainbow"]);
    assert!(out.status.success());
    assert_eq!(state(&addr)["state"]["mode"], 5);
    let out = cli(&addr, &["mode", "0"]);
    assert!(out.status.success());
    assert_eq!(state(&addr)["state"]["modeName"], "Per-Key");

    // Brightness uses the 0..50 range and percentage steps of 10%.
    let out = cli(&addr, &["brightness", "40"]);
    assert!(out.status.success());
    assert_eq!(state(&addr)["state"]["brightness"], 40);
    let out = cli(&addr, &["brightness", "-"]);
    assert!(out.status.success());
    assert_eq!(state(&addr)["state"]["brightness"], 35);

    // Profiles capture and restore the full per-key matrix.
    let out = cli(&addr, &["profile", "save", "Matrix Look"]);
    assert!(
        out.status.success(),
        "profile save failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = cli(&addr, &["keys", "fill", "#0000ff"]);
    assert!(out.status.success());
    assert_eq!(
        state(&addr)["state"]["keys"][5],
        serde_json::json!([0, 0, 255])
    );
    let out = cli(&addr, &["profile", "apply", "Matrix Look"]);
    assert!(
        out.status.success(),
        "profile apply failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = state(&addr);
    assert_eq!(v["state"]["keys"][5], serde_json::json!([0, 255, 0]));
    assert_eq!(v["state"]["brightness"], 35);

    // Doctor exposes ITE details.
    let out = cli(&addr, &["--json", "doctor"]);
    assert!(out.status.success());
    let diag: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(diag["backend"]["kind"], "ite8291");
    assert_eq!(diag["ite"]["rows"], 6);
    assert_eq!(diag["ite"]["cols"], 21);
    assert_eq!(diag["ite"]["keysLit"], 126);

    drop(_daemon);
    drop(bus);
}
