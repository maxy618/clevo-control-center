// SPDX-License-Identifier: GPL-2.0-or-later
//! clevo-ccd — privileged Clevo Control Center daemon.
//!
//! Runs as root (systemd service), owns hardware access and global hotkeys and
//! exposes everything on the system D-Bus as `org.clevocc.ControlCenter`.

use clap::Parser;
use clevo_cc::app::App;
use clevo_cc::evdev::run_evdev_listener;
use clevo_cc::{DBUS_INTERFACE, DBUS_PATH, DBUS_SERVICE, DEFAULT_CONFIG_PATH, DEFAULT_SYSFS_ROOT};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use zbus::fdo;

#[derive(Parser, Debug)]
#[command(name = "clevo-ccd", version, about = "Clevo Control Center daemon")]
struct Args {
    /// Override sysfs root (mainly for tests)
    #[arg(long)]
    sysfs_root: Option<PathBuf>,
    /// Override config file path
    #[arg(long)]
    config: Option<PathBuf>,
    /// Disable the evdev hotkey listener (mainly for tests)
    #[arg(long)]
    no_evdev: bool,
}

struct ControlCenter {
    app: Arc<Mutex<App>>,
}

impl ControlCenter {
    fn app(&self) -> MutexGuard<'_, App> {
        self.app.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn failed(e: impl std::fmt::Display) -> fdo::Error {
    fdo::Error::Failed(e.to_string())
}

#[zbus::interface(name = "org.clevocc.ControlCenter")]
impl ControlCenter {
    fn get_state(&self) -> String {
        self.app().state_json()
    }

    fn get_diagnostics(&self) -> String {
        self.app().diagnostics_json()
    }

    fn set_brightness(&self, level: u32) -> fdo::Result<()> {
        self.app().set_brightness(level).map_err(failed)
    }

    fn set_power(&self, on: bool) -> fdo::Result<()> {
        self.app().set_power(on).map_err(failed)
    }

    fn toggle_power(&self) -> fdo::Result<()> {
        self.app().toggle().map_err(failed)
    }

    fn set_zone_color(&self, zone: u32, r: u8, g: u8, b: u8) -> fdo::Result<()> {
        self.app().set_zone_color(zone, [r, g, b]).map_err(failed)
    }

    fn set_mode(&self, mode: i32) -> fdo::Result<()> {
        if mode < 0 {
            return Err(failed("Mode id must be non-negative"));
        }
        self.app().set_mode(mode as u32).map_err(failed)
    }

    fn next_mode(&self) -> fdo::Result<()> {
        self.app().next_mode().map_err(failed)
    }

    fn set_key_color(&self, row: u32, col: u32, r: u8, g: u8, b: u8) -> fdo::Result<()> {
        self.app()
            .set_key_color(row, col, [r, g, b])
            .map_err(failed)
    }

    fn set_key_matrix(&self, json: String) -> fdo::Result<()> {
        self.app().set_key_matrix_json(&json).map_err(failed)
    }

    fn save_profile(&self, name: String) -> fdo::Result<()> {
        self.app().save_profile(&name).map_err(failed)
    }

    fn apply_profile(&self, name: String) -> fdo::Result<()> {
        self.app().apply_profile(&name).map_err(failed)
    }

    fn delete_profile(&self, name: String) -> fdo::Result<()> {
        self.app().delete_profile(&name).map_err(failed)
    }

    fn set_settings(&self, json: String) -> fdo::Result<()> {
        self.app().update_settings(&json).map_err(failed)
    }

    fn start_capture(&self, timeout_secs: u32) -> fdo::Result<()> {
        self.app()
            .start_capture(timeout_secs as u64)
            .map_err(failed)
    }

    fn poll_capture(&self) -> String {
        self.app().poll_capture_json()
    }

    fn cancel_capture(&self) -> fdo::Result<()> {
        self.app().cancel_capture();
        Ok(())
    }

    fn reload(&self) -> fdo::Result<()> {
        self.app().reload();
        Ok(())
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let sysfs_root = args
        .sysfs_root
        .unwrap_or_else(|| PathBuf::from(DEFAULT_SYSFS_ROOT));
    let config_path = args
        .config
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG_PATH));

    let app = Arc::new(Mutex::new(App::new(&sysfs_root, &config_path)));

    // Apply restore-on-boot state if the device is already available.
    {
        let mut guard = app.lock().unwrap_or_else(|p| p.into_inner());
        guard.tick();
    }

    // Maintenance loop: boot restore retry, resume detection, brightness memory.
    {
        let tick_app = Arc::clone(&app);
        std::thread::Builder::new()
            .name("clevo-cc-tick".into())
            .spawn(move || loop {
                std::thread::sleep(Duration::from_millis(250));
                let mut guard = tick_app.lock().unwrap_or_else(|p| p.into_inner());
                guard.tick();
            })?;
    }

    // Global hotkeys through evdev.
    if !args.no_evdev {
        let ev_app = Arc::clone(&app);
        std::thread::Builder::new()
            .name("clevo-cc-evdev".into())
            .spawn(move || run_evdev_listener(ev_app))?;
    }

    let iface = ControlCenter {
        app: Arc::clone(&app),
    };
    let _conn = zbus::connection::Builder::system()
        .name(DBUS_SERVICE)
        .serve_at(DBUS_PATH, iface)
        .build()
        .await?;

    eprintln!(
        "clevo-ccd {}: ready on {} (sysfs={}, config={})",
        clevo_cc::VERSION,
        DBUS_INTERFACE,
        sysfs_root.display(),
        config_path.display()
    );

    std::future::pending::<()>().await;
    Ok(())
}
