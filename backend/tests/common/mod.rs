// SPDX-License-Identifier: GPL-2.0-or-later
//! Shared fake-sysfs fixtures for integration tests.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

pub struct Fixture {
    pub dir: PathBuf,
    pub root: PathBuf,
    pub config: PathBuf,
}

impl Fixture {
    pub fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "clevo-cc-it-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let root = dir.join("sys");
        let config = dir.join("config.json");
        fs::create_dir_all(root.join("class/leds")).unwrap();
        fs::create_dir_all(root.join("class/dmi/id")).unwrap();
        fs::write(root.join("class/dmi/id/sys_vendor"), "MACHENIKE\n").unwrap();
        fs::write(root.join("class/dmi/id/product_name"), "L15C\n").unwrap();
        fs::write(root.join("class/dmi/id/board_name"), "V157PNPQ-HMx\n").unwrap();
        fs::write(root.join("class/dmi/id/bios_version"), "1.07.08TQLM3\n").unwrap();
        Fixture { dir, root, config }
    }

    pub fn add_rgb(&self, zones: usize, max: u32, brightness: u32, colors: &[[u8; 3]]) {
        for z in 0..zones {
            let name = if z == 0 {
                "rgb:kbd_backlight".to_string()
            } else {
                format!("rgb:kbd_backlight_{z}")
            };
            let p = self.root.join("class/leds").join(&name);
            fs::create_dir_all(&p).unwrap();
            let color = colors.get(z).copied().unwrap_or([0, 0, 0]);
            fs::write(p.join("max_brightness"), format!("{max}\n")).unwrap();
            fs::write(p.join("brightness"), format!("{brightness}\n")).unwrap();
            fs::write(p.join("multi_index"), "red green blue\n").unwrap();
            fs::write(
                p.join("multi_intensity"),
                format!("{} {} {}\n", color[0], color[1], color[2]),
            )
            .unwrap();
        }
    }

    pub fn add_white(&self, max: u32, brightness: u32) {
        let p = self.root.join("class/leds/white:kbd_backlight");
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join("max_brightness"), format!("{max}\n")).unwrap();
        fs::write(p.join("brightness"), format!("{brightness}\n")).unwrap();
    }

    pub fn add_mode_file(&self, mode: u32) {
        let p = self.root.join("devices/platform/clevo_cc");
        fs::create_dir_all(&p).unwrap();
        fs::write(p.join("kbd_backlight_mode"), format!("{mode}\n")).unwrap();
    }

    pub fn add_bound_driver(&self, bus: &str, name: &str) {
        let p = self.root.join("bus").join(bus).join("drivers").join(name);
        fs::create_dir_all(&p).unwrap();
        std::os::unix::fs::symlink("/devices/platform/CLV0001:00", p.join("CLV0001:00")).unwrap();
    }

    pub fn add_module(&self, name: &str) {
        fs::create_dir_all(self.root.join("module").join(name)).unwrap();
    }

    pub fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.root.join(rel))
            .unwrap()
            .trim()
            .to_string()
    }

    pub fn write(&self, rel: &str, value: &str) {
        fs::write(self.root.join(rel), value).unwrap();
    }

    pub fn led(&self, name: &str) -> PathBuf {
        self.root.join("class/leds").join(name)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn config(&self) -> &Path {
        &self.config
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
