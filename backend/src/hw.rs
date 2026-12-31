// SPDX-License-Identifier: GPL-2.0-or-later
//! Unified hardware backend: LED-class sysfs (Clevo / Uniwill / generic) or
//! the userspace ITE 8291 per-key RGB controller on `/dev/hidraw*`.

use crate::error::{Error, Result};
use crate::ite::{self, IteBackend};
use crate::sysfs::{self, BackendInfo, Capabilities, HardwareState};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub enum HwBackend {
    Sysfs { root: PathBuf },
    Ite(IteBackend),
}

impl HwBackend {
    /// Pick the best backend for this machine:
    /// 1. `CLEVO_CC_FAKE_ITE=1` / `CLEVO_CC_BACKEND=mock-ite` → mock ITE (tests, demos)
    /// 2. a supported ITE 8291 hidraw device (unless `CLEVO_CC_BACKEND=sysfs`)
    /// 3. LED-class sysfs devices (`*kbd_backlight*`)
    pub fn detect(sysfs_root: &Path) -> Self {
        let force = std::env::var("CLEVO_CC_BACKEND")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if std::env::var("CLEVO_CC_FAKE_ITE").ok().as_deref() == Some("1") || force == "mock-ite" {
            return HwBackend::Ite(IteBackend::mock());
        }
        if force != "sysfs" {
            if let Some(backend) = IteBackend::open_first(sysfs_root) {
                return HwBackend::Ite(backend);
            }
        }
        HwBackend::Sysfs {
            root: sysfs_root.to_path_buf(),
        }
    }

    pub fn is_ite(&self) -> bool {
        matches!(self, HwBackend::Ite(_))
    }

    pub fn capabilities(&mut self) -> Result<Capabilities> {
        match self {
            HwBackend::Sysfs { root } => {
                let det = sysfs::detect(root)?;
                Ok(sysfs::capabilities(&det))
            }
            HwBackend::Ite(b) => Ok(b.capabilities()),
        }
    }

    pub fn read_state(&mut self) -> Result<HardwareState> {
        match self {
            HwBackend::Sysfs { root } => {
                let det = sysfs::detect(root)?;
                sysfs::read_state(&det)
            }
            HwBackend::Ite(b) => b.read_state(),
        }
    }

    pub fn backend_info(&mut self) -> BackendInfo {
        match self {
            HwBackend::Sysfs { root } => {
                let det = sysfs::detect(root).ok();
                sysfs::backend_info(root, det.as_ref())
            }
            HwBackend::Ite(b) => b.backend_info(),
        }
    }

    pub fn set_brightness(&mut self, level: u32) -> Result<()> {
        match self {
            HwBackend::Sysfs { root } => {
                let det = sysfs::detect(root)?;
                sysfs::write_brightness(&det, level)
            }
            HwBackend::Ite(b) => b.set_brightness(level),
        }
    }

    pub fn set_color(&mut self, zone: u32, rgb: [u8; 3]) -> Result<()> {
        match self {
            HwBackend::Sysfs { root } => {
                let det = sysfs::detect(root)?;
                sysfs::write_color(&det, zone as usize, rgb)
            }
            HwBackend::Ite(b) => {
                if zone != 0 {
                    return Err(Error::invalid(format!(
                        "Color zone {zone} does not exist (keyboard has 1 zone)"
                    )));
                }
                b.set_color(zone, rgb)
            }
        }
    }

    pub fn set_mode(&mut self, id: u32) -> Result<()> {
        match self {
            HwBackend::Sysfs { root } => {
                let det = sysfs::detect(root)?;
                sysfs::write_mode(&det, id)
            }
            HwBackend::Ite(b) => b.set_mode(id),
        }
    }

    pub fn set_key_color(&mut self, row: u32, col: u32, rgb: [u8; 3]) -> Result<()> {
        match self {
            HwBackend::Sysfs { .. } => Err(Error::invalid(
                "Per-key RGB is not supported by this keyboard",
            )),
            HwBackend::Ite(b) => b.set_key_color(row, col, rgb),
        }
    }

    pub fn set_key_matrix(&mut self, colors: &[[u8; 3]]) -> Result<()> {
        match self {
            HwBackend::Sysfs { .. } => Err(Error::invalid(
                "Per-key RGB is not supported by this keyboard",
            )),
            HwBackend::Ite(b) => b.set_key_matrix(colors),
        }
    }

    pub fn mode_name(&mut self, id: u32) -> String {
        match self {
            HwBackend::Sysfs { .. } => sysfs::mode_info(id).label,
            HwBackend::Ite(_) => ite::mode_info(id).label,
        }
    }

    pub fn diagnostics(&mut self, sysfs_root: &Path, config_path: &Path) -> Value {
        match self {
            HwBackend::Sysfs { .. } => sysfs::diagnostics(sysfs_root, config_path),
            HwBackend::Ite(b) => {
                let mut v = sysfs::diagnostics(sysfs_root, config_path);
                let info = b.backend_info();
                let caps = b.capabilities();
                if let Some(obj) = v.as_object_mut() {
                    obj.insert(
                        "backend".into(),
                        serde_json::to_value(&info).unwrap_or(Value::Null),
                    );
                    obj.insert("detected".into(), json!(true));
                    obj.insert("error".into(), Value::Null);
                    obj.insert("modeFile".into(), Value::Null);
                    obj.insert(
                        "leds".into(),
                        json!([{
                            "name": "ITE 8291",
                            "path": b.path,
                            "maxBrightness": caps.brightness_levels,
                            "multiIndex": ["red", "green", "blue"],
                            "rgb": true,
                            "perKey": true,
                            "matrixRows": caps.matrix_rows,
                            "matrixCols": caps.matrix_cols,
                        }]),
                    );
                    obj.insert("allKeyboardLeds".into(), json!([]));
                    obj.insert("ite".into(), b.diagnostics_json());
                }
                v
            }
        }
    }
}
