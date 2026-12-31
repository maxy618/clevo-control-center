// SPDX-License-Identifier: GPL-2.0-or-later
mod common;

use clevo_cc::app::{boottime_ms, App, KeyPressResult};
use clevo_cc::config::{Config, PersistedState};
use clevo_cc::keymap::Modifiers;
use common::Fixture;
use serde_json::Value;

const KEY_KBDILLUMTOGGLE: u16 = 0xe4;
const KEY_F5: u16 = 0x3f;

fn rgb_fixture(tag: &str) -> Fixture {
    let f = Fixture::new(tag);
    f.add_rgb(3, 10, 6, &[[1, 2, 3], [4, 5, 6], [7, 8, 9]]);
    f.add_mode_file(0);
    f.add_bound_driver("platform", "clevo_cc_acpi");
    f
}

fn state(app: &mut App) -> Value {
    serde_json::from_str(&app.state_json()).unwrap()
}

#[test]
fn state_reports_device_capabilities_and_driver() {
    let f = rgb_fixture("state");
    let mut app = App::new(&f.root, &f.config);
    let v = state(&mut app);
    assert_eq!(v["driverReady"], true);
    assert!(v["error"].is_null());
    assert_eq!(v["device"]["vendor"], "MACHENIKE");
    assert_eq!(v["device"]["model"], "L15C");
    assert_eq!(v["backend"]["driver"], "Clevo ACPI");
    assert_eq!(v["backend"]["driverModule"], "clevo_cc_acpi");
    assert_eq!(v["capabilities"]["rgb"], true);
    assert_eq!(v["capabilities"]["zones"], 3);
    assert_eq!(v["capabilities"]["zoneNames"][0], "Left");
    assert_eq!(v["capabilities"]["zoneNames"][1], "Center");
    assert_eq!(v["capabilities"]["zoneNames"][2], "Right");
    assert_eq!(v["capabilities"]["brightnessLevels"], 10);
    assert_eq!(v["capabilities"]["modes"].as_array().unwrap().len(), 8);
    assert_eq!(v["capabilities"]["modes"][0]["label"], "Static");
    assert_eq!(v["state"]["power"], true);
    assert_eq!(v["state"]["brightness"], 6);
    assert_eq!(v["state"]["lastBrightness"], 6);
    assert_eq!(v["state"]["colors"][2], serde_json::json!([7, 8, 9]));
    assert_eq!(v["state"]["mode"], 0);
    assert_eq!(v["state"]["modeName"], "Static");
}

#[test]
fn driver_detection_falls_back_to_module_or_generic() {
    let f = Fixture::new("drv");
    f.add_rgb(1, 10, 5, &[[0, 0, 0]]);
    let mut app = App::new(&f.root, &f.config);
    assert_eq!(state(&mut app)["backend"]["driver"], "Generic LED class");

    f.add_module("clevo_acpi");
    let mut app = App::new(&f.root, &f.config);
    let v = state(&mut app);
    assert_eq!(v["backend"]["driver"], "Clevo ACPI");
    assert_eq!(v["backend"]["driverModule"], "clevo_acpi");
}

#[test]
fn power_brightness_and_toggle_restore_last_level() {
    let f = rgb_fixture("power");
    let mut app = App::new(&f.root, &f.config);

    app.set_brightness(6).unwrap();
    app.set_power(false).unwrap();
    let v = state(&mut app);
    assert_eq!(v["state"]["power"], false);
    assert_eq!(v["state"]["brightness"], 0);
    assert_eq!(v["state"]["lastBrightness"], 6);
    assert_eq!(f.read("class/leds/rgb:kbd_backlight/brightness"), "0");

    app.toggle().unwrap();
    let v = state(&mut app);
    assert_eq!(v["state"]["brightness"], 6);
    assert_eq!(v["state"]["power"], true);

    app.brightness_step(-2).unwrap();
    assert_eq!(state(&mut app)["state"]["brightness"], 4);
    app.brightness_step(1).unwrap();
    assert_eq!(state(&mut app)["state"]["brightness"], 5);

    app.set_brightness(10).unwrap();
    app.brightness_step(1).unwrap();
    assert_eq!(state(&mut app)["state"]["brightness"], 10);

    app.set_brightness(0).unwrap();
    app.brightness_step(-1).unwrap();
    assert_eq!(state(&mut app)["state"]["brightness"], 0);
    app.brightness_step(1).unwrap();
    assert_eq!(state(&mut app)["state"]["brightness"], 10);

    app.set_brightness(999).unwrap();
    assert_eq!(state(&mut app)["state"]["brightness"], 10);
}

#[test]
fn toggle_from_off_without_history_turns_on_at_default_level() {
    let f = rgb_fixture("firsttoggle");
    f.write("class/leds/rgb:kbd_backlight/brightness", "0");
    let mut app = App::new(&f.root, &f.config);
    app.toggle().unwrap();
    assert_eq!(state(&mut app)["state"]["brightness"], 10);
}

#[test]
fn zone_color_switches_effect_to_static_and_auto_powers_on() {
    let f = rgb_fixture("color");
    let mut app = App::new(&f.root, &f.config);
    app.set_mode(2).unwrap();
    assert_eq!(f.read("devices/platform/clevo_cc/kbd_backlight_mode"), "2");

    app.set_zone_color(1, [255, 0, 128]).unwrap();
    assert_eq!(f.read("devices/platform/clevo_cc/kbd_backlight_mode"), "0");
    assert_eq!(
        f.read("class/leds/rgb:kbd_backlight_1/multi_intensity"),
        "255 0 128"
    );
    let v = state(&mut app);
    assert_eq!(v["state"]["colors"][1], serde_json::json!([255, 0, 128]));
    assert_eq!(v["state"]["mode"], 0);
    assert_eq!(v["state"]["modeName"], "Static");

    // Zone out of range.
    assert!(app.set_zone_color(3, [1, 2, 3]).is_err());

    // Color choice while off powers the keyboard back on.
    app.set_power(false).unwrap();
    app.set_mode(4).unwrap();
    assert_eq!(state(&mut app)["state"]["power"], true);
    app.set_power(false).unwrap();
    app.set_zone_color(2, [10, 20, 30]).unwrap();
    let v = state(&mut app);
    assert_eq!(v["state"]["power"], true);
    assert_eq!(v["state"]["colors"][2], serde_json::json!([10, 20, 30]));
}

#[test]
fn modes_cycle_and_validate() {
    let f = rgb_fixture("modes");
    let mut app = App::new(&f.root, &f.config);
    assert!(app.set_mode(9).is_err());
    app.next_mode().unwrap();
    assert_eq!(state(&mut app)["state"]["mode"], 1);
    app.next_mode().unwrap();
    assert_eq!(state(&mut app)["state"]["modeName"], "Cycle");
    app.set_mode(7).unwrap();
    app.next_mode().unwrap();
    assert_eq!(state(&mut app)["state"]["mode"], 0);
}

#[test]
fn white_keyboard_has_no_rgb_or_modes() {
    let f = Fixture::new("white");
    f.add_white(2, 1);
    let mut app = App::new(&f.root, &f.config);
    let v = state(&mut app);
    assert_eq!(v["driverReady"], true);
    assert_eq!(v["capabilities"]["rgb"], false);
    assert_eq!(v["capabilities"]["zones"], 1);
    assert_eq!(v["capabilities"]["brightnessLevels"], 2);
    assert_eq!(v["capabilities"]["modes"].as_array().unwrap().len(), 0);
    assert_eq!(v["capabilities"]["zoneNames"][0], "Keyboard");
    assert!(app.set_zone_color(0, [1, 2, 3]).is_err());
    assert!(app.set_mode(1).is_err());
    app.brightness_step(1).unwrap();
    assert_eq!(state(&mut app)["state"]["brightness"], 2);
    app.set_power(false).unwrap();
    app.toggle().unwrap();
    assert_eq!(state(&mut app)["state"]["brightness"], 2);
}

#[test]
fn profiles_save_apply_delete_and_cleanup_hotkeys() {
    let f = rgb_fixture("profiles");
    let mut app = App::new(&f.root, &f.config);

    app.set_brightness(8).unwrap();
    app.set_zone_color(0, [255, 0, 0]).unwrap();
    app.save_profile("Aurora").unwrap();

    app.set_brightness(2).unwrap();
    app.set_mode(3).unwrap();
    app.save_profile("Night").unwrap();
    assert_eq!(state(&mut app)["profiles"].as_array().unwrap().len(), 2);

    app.set_brightness(5).unwrap();
    app.set_mode(1).unwrap();
    app.apply_profile("Aurora").unwrap();
    let v = state(&mut app);
    assert_eq!(v["state"]["brightness"], 8);
    assert_eq!(v["state"]["mode"], 0);
    assert_eq!(v["state"]["colors"][0], serde_json::json!([255, 0, 0]));

    app.apply_profile("Night").unwrap();
    let v = state(&mut app);
    assert_eq!(v["state"]["brightness"], 2);
    assert_eq!(v["state"]["mode"], 3);
    assert_eq!(v["state"]["modeName"], "Dance");

    // Hotkey bound to the profile is removed when the profile is deleted.
    app.update_settings(
        r#"{"hotkeys":[{"action":"profile:Aurora","key":"KEY_F5","modifiers":["ctrl"]}]}"#,
    )
    .unwrap();
    assert_eq!(
        state(&mut app)["settings"]["hotkeys"][0]["action"],
        "profile:Aurora"
    );
    app.delete_profile("Aurora").unwrap();
    let v = state(&mut app);
    assert_eq!(v["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(v["settings"]["hotkeys"].as_array().unwrap().len(), 0);
    assert!(app.apply_profile("Aurora").is_err());
    assert!(app.delete_profile("Aurora").is_err());
    assert!(app.save_profile("   ").is_err());

    // Saved profiles survive a restart.
    let mut app2 = App::new(&f.root, &f.config);
    assert_eq!(state(&mut app2)["profiles"][0]["name"], "Night");
}

#[test]
fn settings_partial_update_and_validation() {
    let f = rgb_fixture("settings");
    let mut app = App::new(&f.root, &f.config);

    app.update_settings(r#"{"restoreOnResume":false,"closeToTray":true}"#)
        .unwrap();
    let v = state(&mut app);
    assert_eq!(v["settings"]["restoreOnResume"], false);
    assert_eq!(v["settings"]["closeToTray"], true);
    assert_eq!(v["settings"]["restoreOnBoot"], true);
    assert_eq!(v["settings"]["hotkeys"].as_array().unwrap().len(), 4);

    assert!(app.update_settings("not json").is_err());
    assert!(app
        .update_settings(r#"{"hotkeys":[{"action":"toggle","key":"KEY_NOPE","modifiers":[]}]}"#)
        .is_err());
    assert!(app
        .update_settings(
            r#"{"hotkeys":[{"action":"toggle","key":"KEY_F5","modifiers":["hyper"]}]}"#
        )
        .is_err());
    assert!(app
        .update_settings(
            r#"{"hotkeys":[{"action":"profile:Missing","key":"KEY_F5","modifiers":[]}]}"#
        )
        .is_err());
    assert!(app
        .update_settings(
            r#"{"hotkeys":[{"action":"toggle","key":"KEY_F5","modifiers":[]},{"action":"off","key":"KEY_F5","modifiers":[]}]}"#
        )
        .is_err());
    // Nothing was changed by the failed updates.
    assert_eq!(
        state(&mut app)["settings"]["hotkeys"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn hotkeys_toggle_brightness_and_respect_modifiers() {
    let f = rgb_fixture("hotkeys");
    let mut app = App::new(&f.root, &f.config);
    app.set_brightness(6).unwrap();

    let none = Modifiers::default();
    match app.handle_key_press(KEY_KBDILLUMTOGGLE, &none) {
        KeyPressResult::Action { action, result } => {
            assert_eq!(action, "toggle");
            result.unwrap();
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(state(&mut app)["state"]["brightness"], 0);

    // Default brightness-up key restores the remembered level from off.
    match app.handle_key_press(0xe6, &none) {
        KeyPressResult::Action { action, result } => {
            assert_eq!(action, "brightness_up");
            result.unwrap();
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(state(&mut app)["state"]["brightness"], 6);

    // Unbound keys are ignored.
    assert!(matches!(
        app.handle_key_press(KEY_F5, &none),
        KeyPressResult::Ignored
    ));

    // Custom combo with modifiers.
    app.update_settings(
        r#"{"hotkeys":[{"action":"toggle","key":"KEY_F5","modifiers":["ctrl"]},{"action":"brightness_down","key":"KEY_F6","modifiers":[]}]}"#,
    )
    .unwrap();
    assert!(matches!(
        app.handle_key_press(KEY_F5, &none),
        KeyPressResult::Ignored
    ));
    let ctrl = Modifiers {
        ctrl: true,
        ..Default::default()
    };
    match app.handle_key_press(KEY_F5, &ctrl) {
        KeyPressResult::Action { action, result } => {
            assert_eq!(action, "toggle");
            result.unwrap();
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(state(&mut app)["state"]["brightness"], 0);

    // Disabled hotkeys do nothing.
    app.update_settings(r#"{"hotkeysEnabled":false}"#).unwrap();
    assert!(matches!(
        app.handle_key_press(0x3f, &ctrl),
        KeyPressResult::Ignored
    ));
}

#[test]
fn capture_records_next_key_and_consumes_it() {
    let f = rgb_fixture("capture");
    let mut app = App::new(&f.root, &f.config);
    app.set_brightness(6).unwrap();

    app.start_capture(5).unwrap();
    let ctrl_alt = Modifiers {
        ctrl: true,
        alt: true,
        ..Default::default()
    };
    match app.handle_key_press(KEY_F5, &ctrl_alt) {
        KeyPressResult::Captured(cap) => {
            assert_eq!(cap.key, "KEY_F5");
            assert_eq!(cap.modifiers, vec!["ctrl", "alt"]);
        }
        other => panic!("unexpected: {other:?}"),
    }
    // Toggle hotkey was not triggered while capturing.
    assert_eq!(state(&mut app)["state"]["brightness"], 6);
    assert_eq!(state(&mut app)["hotkeys"]["captureActive"], true);

    let poll: Value = serde_json::from_str(&app.poll_capture_json()).unwrap();
    assert_eq!(poll["done"], true);
    assert_eq!(poll["key"], "KEY_F5");
    assert_eq!(poll["modifiers"], serde_json::json!(["ctrl", "alt"]));
    let after: Value = serde_json::from_str(&app.poll_capture_json()).unwrap();
    assert_eq!(after["done"], true);
    assert!(after["error"].is_string());

    app.start_capture(5).unwrap();
    app.cancel_capture();
    let after: Value = serde_json::from_str(&app.poll_capture_json()).unwrap();
    assert!(after["error"].as_str().unwrap().contains("No key capture"));
}

#[test]
fn capture_times_out() {
    let f = rgb_fixture("capturetimeout");
    let mut app = App::new(&f.root, &f.config);
    app.start_capture(1).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let poll: Value = serde_json::from_str(&app.poll_capture_json()).unwrap();
    assert_eq!(poll["done"], true);
    assert!(poll["error"].as_str().unwrap().contains("Timed out"));
    assert_eq!(state(&mut app)["hotkeys"]["captureActive"], false);
}

#[test]
fn boot_restore_applies_saved_state_when_device_appears() {
    let f = Fixture::new("boot");
    // No backlight yet; write a config with a saved desired state.
    let cfg = Config {
        restore_on_boot: true,
        restore_on_resume: true,
        last_state: Some(PersistedState {
            brightness: 7,
            colors: vec![[10, 20, 30], [40, 50, 60], [70, 80, 90]],
            mode: Some(0),
            keys: None,
        }),
        last_brightness: Some(7),
        ..Default::default()
    };
    cfg.save(&f.config).unwrap();

    let mut app = App::new(&f.root, &f.config);
    app.tick();
    assert_eq!(state(&mut app)["driverReady"], false);

    f.add_rgb(3, 10, 2, &[[0, 0, 0]; 3]);
    f.add_mode_file(5);
    app.tick();

    let v = state(&mut app);
    assert_eq!(v["driverReady"], true);
    assert_eq!(v["state"]["brightness"], 7);
    assert_eq!(v["state"]["mode"], 0);
    assert_eq!(v["state"]["colors"][0], serde_json::json!([10, 20, 30]));
    assert_eq!(v["state"]["colors"][2], serde_json::json!([70, 80, 90]));
}

#[test]
fn restore_on_boot_can_be_disabled() {
    let f = Fixture::new("noboot");
    let cfg = Config {
        restore_on_boot: false,
        last_state: Some(PersistedState {
            brightness: 7,
            colors: vec![],
            mode: None,
            keys: None,
        }),
        ..Default::default()
    };
    cfg.save(&f.config).unwrap();
    f.add_rgb(1, 10, 2, &[[0, 0, 0]]);
    let mut app = App::new(&f.root, &f.config);
    app.tick();
    assert_eq!(state(&mut app)["state"]["brightness"], 2);
}

#[test]
fn resume_restore_triggers_after_boottime_gap() {
    let f = rgb_fixture("resume");
    let mut app = App::new(&f.root, &f.config);
    app.set_brightness(6).unwrap();
    app.set_zone_color(0, [200, 100, 50]).unwrap();

    // External hardware change while awake is not overwritten by a normal tick.
    f.write("class/leds/rgb:kbd_backlight/brightness", "2");
    f.write("devices/platform/clevo_cc/kbd_backlight_mode", "4");
    app.tick_at(boottime_ms());
    let v = state(&mut app);
    assert_eq!(v["state"]["brightness"], 2);
    assert_eq!(v["state"]["mode"], 4);

    // A >5 s jump in CLOCK_BOOTTIME means the machine resumed from sleep.
    let now = boottime_ms();
    app.tick_at(now + 6001);
    let v = state(&mut app);
    assert_eq!(v["state"]["brightness"], 6);
    assert_eq!(v["state"]["mode"], 0);
    assert_eq!(v["state"]["colors"][0], serde_json::json!([200, 100, 50]));
}

#[test]
fn corrupt_config_is_backed_up_and_surfaced() {
    let f = rgb_fixture("corrupt");
    std::fs::write(&f.config, "{broken").unwrap();
    let mut app = App::new(&f.root, &f.config);
    let v = state(&mut app);
    assert_eq!(v["driverReady"], true);
    let warnings = v["backend"]["warnings"].as_array().unwrap();
    assert!(warnings
        .iter()
        .any(|w| w.as_str().unwrap().contains("invalid")));
    assert!(f.config.with_extension("json.bak").exists());
}

#[test]
fn reload_picks_up_external_config_changes() {
    let f = rgb_fixture("reload");
    let mut app = App::new(&f.root, &f.config);
    assert_eq!(state(&mut app)["settings"]["closeToTray"], false);
    let mut cfg = Config::load(&f.config).0;
    cfg.close_to_tray = true;
    cfg.save(&f.config).unwrap();
    assert_eq!(state(&mut app)["settings"]["closeToTray"], false);
    app.reload();
    assert_eq!(state(&mut app)["settings"]["closeToTray"], true);
}

#[test]
fn no_device_state_is_not_ready_and_actions_fail_cleanly() {
    let f = Fixture::new("nodev");
    let mut app = App::new(&f.root, &f.config);
    let v = state(&mut app);
    assert_eq!(v["driverReady"], false);
    assert!(v["error"]
        .as_str()
        .unwrap()
        .contains("No keyboard backlight"));
    assert_eq!(v["backend"]["kind"], "none");
    assert!(app.set_brightness(5).is_err());
    assert!(app.toggle().is_err());
    // Hotkey actions failing must not panic.
    match app.handle_key_press(KEY_KBDILLUMTOGGLE, &Modifiers::default()) {
        KeyPressResult::Action { result, .. } => assert!(result.is_err()),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn full_range_brightness_steps_by_ten_percent() {
    let f = Fixture::new("fullrange");
    f.add_rgb(1, 255, 180, &[[0, 229, 255]]);
    f.add_mode_file(0);
    let mut app = App::new(&f.root, &f.config);
    app.set_brightness(200).unwrap();
    app.brightness_step(-1).unwrap();
    assert_eq!(state(&mut app)["state"]["brightness"], 175);
    app.brightness_step(1).unwrap();
    assert_eq!(state(&mut app)["state"]["brightness"], 200);
    app.set_brightness(10).unwrap();
    app.brightness_step(-1).unwrap();
    assert_eq!(state(&mut app)["state"]["brightness"], 0);
    app.brightness_step(1).unwrap();
    assert_eq!(state(&mut app)["state"]["brightness"], 10);
}

#[test]
fn effect_restore_preserves_zone_colors_and_returning_to_static_reapplies_them() {
    let f = rgb_fixture("effectcolors");
    let mut app = App::new(&f.root, &f.config);
    app.set_zone_color(0, [10, 20, 30]).unwrap();
    app.set_zone_color(1, [40, 50, 60]).unwrap();
    app.set_mode(4).unwrap();
    assert_eq!(f.read("devices/platform/clevo_cc/kbd_backlight_mode"), "4");

    // Simulate firmware resetting the stored colors while the effect is active.
    f.write(
        "class/leds/rgb:kbd_backlight/multi_intensity",
        "255 255 255",
    );
    f.write(
        "class/leds/rgb:kbd_backlight_1/multi_intensity",
        "255 255 255",
    );
    let now = boottime_ms();
    app.tick_at(now + 6001);
    assert_eq!(
        f.read("class/leds/rgb:kbd_backlight/multi_intensity"),
        "10 20 30"
    );
    assert_eq!(
        f.read("class/leds/rgb:kbd_backlight_1/multi_intensity"),
        "40 50 60"
    );
    assert_eq!(f.read("devices/platform/clevo_cc/kbd_backlight_mode"), "4");

    app.set_mode(0).unwrap();
    let v = state(&mut app);
    assert_eq!(v["state"]["mode"], 0);
    assert_eq!(v["state"]["colors"][0], serde_json::json!([10, 20, 30]));
    assert_eq!(v["state"]["colors"][1], serde_json::json!([40, 50, 60]));
}
