// SPDX-License-Identifier: GPL-2.0-or-later
//! Userspace driver for the ITE 8291 (rev 0.03) RGB keyboard controller.
//!
//! Many Tongfang / Uniwill / Machenike gaming laptops wire their per-key RGB
//! keyboard to an ITE 8291 USB HID controller (048d:6004, 6006, 600a, 600b,
//! ce00). The protocol is documented by the `ite8291r3-ctl` project; this
//! module implements it directly on top of `/dev/hidraw*` so no out-of-tree
//! kernel driver is needed.
//!
//! Protocol summary (8-byte HID feature reports):
//!   set params:  `08 [power 1=off 2=on] [effect] [speed] [brightness] [color] [behaviour] [save]`
//!   user mode:   effect `0x33`, then for every row: `16 00 [row] ...` + 65-byte row on interrupt OUT
//!   brightness:  `09 02 [brightness] ...`
//!   palette:     `14 00 [slot 1..7] [r] [g] [b] 00 00`
//!   get effect:  send `88 ...`, then GET_FEATURE -> control/effect/speed/brightness/color/behaviour/save
//!   fw version:  send `80 ...`, then GET_FEATURE -> [.., high, low, test, customer]

use crate::error::{Error, Result};
use crate::sysfs::{BackendInfo, Capabilities, HardwareState, ModeInfo};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

pub const ROWS: usize = 6;
pub const COLS: usize = 21;
pub const MATRIX_LEN: usize = ROWS * COLS;
pub const BRIGHTNESS_MAX: u32 = 50;
pub const DEFAULT_BRIGHTNESS: u8 = 25;
pub const VENDOR_ID: u16 = 0x048d;
pub const SUPPORTED_PIDS: &[u16] = &[0x6004, 0x6006, 0x600a, 0x600b, 0xce00];

pub const ITE_MODES: &[(u32, &str, &str)] = &[
    (0, "CUSTOM", "Per-Key"),
    (2, "BREATHE", "Breathe"),
    (3, "WAVE", "Wave"),
    (4, "RANDOM_COLOR", "Random"),
    (5, "RAINBOW", "Rainbow"),
    (6, "RIPPLE", "Ripple"),
    (9, "MARQUEE", "Marquee"),
    (10, "RAINDROP", "Raindrop"),
    (14, "AURORA", "Aurora"),
    (17, "FIREWORKS", "Fireworks"),
];

const DEFAULT_PALETTE: [[u8; 3]; 7] = [
    [255, 0, 0],
    [255, 28, 0],
    [255, 119, 0],
    [0, 255, 0],
    [0, 0, 255],
    [0, 255, 255],
    [255, 0, 255],
];

/// Firmware effect behaviour: (uses palette color, behaviour byte).
fn effect_spec(id: u32) -> Option<(bool, u8)> {
    match id {
        2 => Some((true, 0)),  // breathe
        3 => Some((false, 2)), // wave, direction left
        4 => Some((true, 0)),  // random / reactive
        5 => Some((false, 0)), // rainbow
        6 => Some((true, 0)),  // ripple
        9 => Some((false, 0)), // marquee
        10 => Some((true, 0)), // raindrop
        14 => Some((true, 0)), // aurora
        17 => Some((true, 0)), // fireworks
        _ => None,
    }
}

pub fn all_modes() -> Vec<ModeInfo> {
    ITE_MODES
        .iter()
        .map(|(id, name, label)| ModeInfo {
            id: *id,
            name: (*name).to_string(),
            label: (*label).to_string(),
        })
        .collect()
}

pub fn mode_info(id: u32) -> ModeInfo {
    match ITE_MODES.iter().find(|(mid, _, _)| *mid == id) {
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

pub fn zone_names() -> Vec<String> {
    vec!["Keyboard".to_string()]
}

pub fn make_cmd(payload: &[u8]) -> [u8; 8] {
    let mut buf = [0u8; 8];
    let n = payload.len().min(8);
    buf[..n].copy_from_slice(&payload[..n]);
    buf
}

/// Row layout accepted by write_row(): `[0, blue×21, green×21, red×21, 0]`.
pub fn encode_row(row: &[[u8; 3]]) -> [u8; 65] {
    let mut buf = [0u8; 65];
    for (col, [r, g, b]) in row.iter().enumerate().take(COLS) {
        buf[1 + col] = *b;
        buf[1 + COLS + col] = *g;
        buf[1 + 2 * COLS + col] = *r;
    }
    buf
}

/// Low-level transport so the protocol can be unit-tested without hardware.
pub trait IteTransport: Send {
    fn set_feature(&mut self, buf: &[u8; 8]) -> Result<()>;
    fn get_feature(&mut self, buf: &mut [u8; 8]) -> Result<()>;
    fn write_row(&mut self, buf: &[u8; 65]) -> Result<()>;
}

// ---- hidraw transport -----------------------------------------------------

const IOC_READ: u64 = 2;
const IOC_WRITE: u64 = 1;
const fn ioc(dir: u64, ty: u8, nr: u8, size: usize) -> u64 {
    (dir << 30) | ((size as u64) << 16) | ((ty as u64) << 8) | (nr as u64)
}
const HIDIOCSFEATURE_8: u64 = ioc(IOC_WRITE | IOC_READ, b'H', 0x06, 8);
const HIDIOCGFEATURE_8: u64 = ioc(IOC_WRITE | IOC_READ, b'H', 0x07, 8);

pub struct HidrawTransport {
    file: File,
    path: PathBuf,
}

impl HidrawTransport {
    pub fn open_any(path: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open(path)
            .map_err(|e| Error::io(path, e))?;
        Ok(HidrawTransport {
            file,
            path: path.to_path_buf(),
        })
    }
}

impl IteTransport for HidrawTransport {
    fn set_feature(&mut self, buf: &[u8; 8]) -> Result<()> {
        let mut tmp = *buf;
        // SAFETY: ioctl HIDIOCSFEATURE(8) reads 8 bytes from the buffer.
        let rc = unsafe {
            libc::ioctl(
                self.file.as_raw_fd(),
                HIDIOCSFEATURE_8 as _,
                tmp.as_mut_ptr(),
            )
        };
        if rc < 0 {
            return Err(Error::io(&self.path, std::io::Error::last_os_error()));
        }
        Ok(())
    }

    fn get_feature(&mut self, buf: &mut [u8; 8]) -> Result<()> {
        // The first byte selects the report number (0 = unnumbered feature report).
        buf[0] = 0;
        // SAFETY: ioctl HIDIOCGFEATURE(8) writes at most 8 bytes into the buffer.
        let rc = unsafe {
            libc::ioctl(
                self.file.as_raw_fd(),
                HIDIOCGFEATURE_8 as _,
                buf.as_mut_ptr(),
            )
        };
        if rc < 0 {
            return Err(Error::io(&self.path, std::io::Error::last_os_error()));
        }
        Ok(())
    }

    fn write_row(&mut self, buf: &[u8; 65]) -> Result<()> {
        self.file
            .write_all(buf)
            .map_err(|e| Error::io(&self.path, e))
    }
}

/// Inspect `/sys/class/hidraw` and return candidate ITE 8291 hidraw nodes.
pub fn find_hidraw_devices(sysfs_root: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let dir = sysfs_root.join("class/hidraw");
    let Ok(rd) = fs::read_dir(&dir) else {
        return found;
    };
    let mut names: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("hidraw"))
        .collect();
    names.sort();
    for name in names {
        let uevent = sysfs_root
            .join("class/hidraw")
            .join(&name)
            .join("device/uevent");
        let Ok(text) = fs::read_to_string(&uevent) else {
            continue;
        };
        let mut matched = false;
        for line in text.lines() {
            let Some(rest) = line.strip_prefix("HID_ID=") else {
                continue;
            };
            // HID_ID=bus:vid:pid (hex, 4 digits each)
            let parts: Vec<&str> = rest.split(':').collect();
            if parts.len() == 3 {
                let vid = u16::from_str_radix(parts[1], 16).unwrap_or(0);
                let pid = u16::from_str_radix(parts[2], 16).unwrap_or(0);
                if vid == VENDOR_ID && SUPPORTED_PIDS.contains(&pid) {
                    matched = true;
                }
            }
        }
        if matched {
            found.push((PathBuf::from("/dev").join(&name), name));
        }
    }
    found
}

// ---- high-level backend ---------------------------------------------------

pub struct IteBackend {
    transport: Box<dyn IteTransport>,
    pub path: String,
    keys: Vec<[u8; 3]>,
    color: [u8; 3],
    brightness: u8,
    mode: u32,
    power: bool,
    fw: Option<(u8, u8, u8, u8)>,
    warnings: Vec<String>,
    query_failed_logged: bool,
}

impl IteBackend {
    pub fn open(path: &Path) -> Result<Self> {
        let tr = HidrawTransport::open_any(path)?;
        Ok(Self::from_transport(
            Box::new(tr),
            path.display().to_string(),
        ))
    }

    /// Scan sysfs for ITE 8291 hidraw devices and open the first usable one.
    pub fn open_first(sysfs_root: &Path) -> Option<Self> {
        for (dev_path, name) in find_hidraw_devices(sysfs_root) {
            match HidrawTransport::open_any(&dev_path) {
                Ok(tr) => {
                    let _ = name;
                    return Some(Self::from_transport(
                        Box::new(tr),
                        dev_path.display().to_string(),
                    ));
                }
                Err(e) => {
                    eprintln!("clevo-cc: found ITE candidate {name} but could not open it: {e}")
                }
            }
        }
        None
    }

    pub fn mock() -> Self {
        Self::from_transport(Box::new(MockTransport::new()), "mock-ite8291".to_string())
    }

    pub fn from_transport(transport: Box<dyn IteTransport>, label: String) -> Self {
        let mut backend = IteBackend {
            transport,
            path: label,
            keys: vec![[0, 0, 0]; MATRIX_LEN],
            color: [0, 229, 255],
            brightness: DEFAULT_BRIGHTNESS,
            mode: 0,
            power: true,
            fw: None,
            warnings: Vec::new(),
            query_failed_logged: false,
        };
        match backend.query_fw() {
            Ok(Some(v)) => backend.fw = Some(v),
            Ok(None) => {}
            Err(e) => {
                if backend.warnings.len() < 4 {
                    backend
                        .warnings
                        .push(format!("ITE firmware version query failed: {e}"));
                }
            }
        }
        match backend.query_effect() {
            Ok(_) => {}
            Err(e) => {
                if backend.warnings.len() < 4 {
                    backend
                        .warnings
                        .push(format!("ITE state query failed: {e}"));
                }
            }
        }
        backend
    }

    fn send(&mut self, cmd: [u8; 8]) -> Result<()> {
        self.transport.set_feature(&cmd)
    }

    fn query_fw(&mut self) -> Result<Option<(u8, u8, u8, u8)>> {
        self.send(make_cmd(&[0x80]))?;
        let mut buf = [0u8; 8];
        self.transport.get_feature(&mut buf)?;
        if buf[1] == 0 && buf[2] == 0 && buf[3] == 0 && buf[4] == 0 {
            return Ok(None);
        }
        Ok(Some((buf[1], buf[2], buf[3], buf[4])))
    }

    fn query_effect(&mut self) -> Result<()> {
        self.send(make_cmd(&[0x88]))?;
        let mut buf = [0u8; 8];
        self.transport.get_feature(&mut buf)?;
        let control = buf[1];
        let effect = buf[2];
        let brightness = buf[4];
        let color_idx = buf[5];
        self.power = control != 0x01;
        self.mode = if effect == 0x33 || effect == 0x00 {
            0
        } else {
            effect as u32
        };
        if self.power && brightness > 0 {
            self.brightness = brightness.min(BRIGHTNESS_MAX as u8);
        }
        if self.mode != 0 && (1..=7).contains(&color_idx) {
            self.color = DEFAULT_PALETTE[(color_idx - 1) as usize];
        }
        Ok(())
    }

    fn enable_user_mode(&mut self, brightness: u8) -> Result<()> {
        self.send(make_cmd(&[
            0x08, 0x02, 0x33, 0x00, brightness, 0x00, 0x00, 0x00,
        ]))
    }

    fn write_rows(&mut self) -> Result<()> {
        for row in 0..ROWS {
            self.send(make_cmd(&[0x16, 0x00, row as u8]))?;
            let slice = &self.keys[row * COLS..(row + 1) * COLS];
            let buf = encode_row(slice);
            self.transport.write_row(&buf)?;
        }
        Ok(())
    }

    fn program_effect(&mut self, id: u32) -> Result<()> {
        let Some((uses_color, behavior)) = effect_spec(id) else {
            return Err(Error::invalid(format!("Unknown ITE 8291 effect id {id}")));
        };
        if uses_color {
            let [r, g, b] = self.color;
            self.send(make_cmd(&[0x14, 0x00, 0x01, r, g, b, 0x00, 0x00]))?;
        }
        let color = if uses_color { 1 } else { 0 };
        self.send(make_cmd(&[
            0x08,
            0x02,
            id as u8,
            5, // speed
            self.brightness,
            color,
            behavior,
            0,
        ]))?;
        self.mode = id;
        self.power = true;
        Ok(())
    }

    pub fn capabilities(&self) -> Capabilities {
        Capabilities {
            rgb: true,
            zones: 1,
            zone_names: zone_names(),
            brightness_levels: BRIGHTNESS_MAX,
            modes: all_modes(),
            per_key: true,
            matrix_rows: ROWS,
            matrix_cols: COLS,
        }
    }

    pub fn backend_info(&self) -> BackendInfo {
        BackendInfo {
            kind: "ite8291".into(),
            driver: "ITE 8291 USB HID".into(),
            driver_module: None,
            leds: vec![self.path.clone()],
            mode_file: None,
            warnings: self.warnings.clone(),
        }
    }

    pub fn read_state(&mut self) -> Result<HardwareState> {
        if let Err(e) = self.query_effect() {
            if !self.query_failed_logged {
                self.query_failed_logged = true;
                if self.warnings.len() < 4 {
                    self.warnings.push(format!("ITE state query failed: {e}"));
                }
            }
        }
        let power = self.power && self.brightness > 0;
        Ok(HardwareState {
            power,
            brightness: if power { self.brightness as u32 } else { 0 },
            colors: vec![self.color],
            mode: Some(self.mode),
            keys: Some(self.keys.clone()),
        })
    }

    pub fn set_brightness(&mut self, level: u32) -> Result<()> {
        let level = level.min(BRIGHTNESS_MAX) as u8;
        if level == 0 {
            self.send(make_cmd(&[0x08, 0x01]))?;
            self.power = false;
            return Ok(());
        }
        self.brightness = level;
        self.power = true;
        if self.mode == 0 {
            self.enable_user_mode(level)?;
            self.write_rows()?;
        } else if effect_spec(self.mode).is_some() {
            self.program_effect(self.mode)?;
        } else {
            self.send(make_cmd(&[0x09, 0x02, level]))?;
        }
        Ok(())
    }

    pub fn set_mode(&mut self, id: u32) -> Result<()> {
        if !ITE_MODES.iter().any(|(mid, _, _)| *mid == id) {
            return Err(Error::invalid(format!("Unknown ITE 8291 mode id {id}")));
        }
        if id == 0 {
            if self.keys.iter().all(|k| *k == [0, 0, 0]) {
                self.keys.fill(self.color);
            }
            self.mode = 0;
            self.power = true;
            self.enable_user_mode(self.brightness)?;
            self.write_rows()?;
        } else {
            self.program_effect(id)?;
        }
        Ok(())
    }

    pub fn set_color(&mut self, _zone: u32, rgb: [u8; 3]) -> Result<()> {
        self.color = rgb;
        self.keys.fill(rgb);
        self.mode = 0;
        self.power = true;
        self.enable_user_mode(self.brightness)?;
        self.write_rows()
    }

    pub fn set_key_color(&mut self, row: u32, col: u32, rgb: [u8; 3]) -> Result<()> {
        let (r, c) = (row as usize, col as usize);
        if r >= ROWS || c >= COLS {
            return Err(Error::invalid(format!(
                "Key index out of range: row {row}, column {col} (matrix is {ROWS}x{COLS})"
            )));
        }
        self.keys[r * COLS + c] = rgb;
        if self.keys.iter().all(|k| *k == rgb) && rgb != [0, 0, 0] {
            self.color = rgb;
        }
        self.mode = 0;
        self.power = true;
        self.enable_user_mode(self.brightness)?;
        self.write_rows()
    }

    pub fn set_key_matrix(&mut self, matrix: &[[u8; 3]]) -> Result<()> {
        if matrix.len() != MATRIX_LEN {
            return Err(Error::invalid(format!(
                "Key matrix must have {MATRIX_LEN} entries ({ROWS}x{COLS}), got {}",
                matrix.len()
            )));
        }
        self.keys.copy_from_slice(matrix);
        if let Some(first) = matrix.first() {
            if *first != [0, 0, 0] && matrix.iter().all(|k| k == first) {
                self.color = *first;
            }
        }
        self.mode = 0;
        self.power = true;
        self.enable_user_mode(self.brightness)?;
        self.write_rows()
    }

    pub fn firmware_version(&self) -> Option<String> {
        self.fw.map(|(a, b, c, d)| format!("{a}.{b}.{c}.{d}"))
    }

    pub fn current_keys(&self) -> &[[u8; 3]] {
        &self.keys
    }

    pub fn current_mode(&self) -> u32 {
        self.mode
    }

    pub fn current_brightness(&self) -> u8 {
        self.brightness
    }

    pub fn diagnostics_json(&self) -> serde_json::Value {
        serde_json::json!({
            "hidraw": self.path,
            "firmware": self.firmware_version(),
            "rows": ROWS,
            "cols": COLS,
            "mode": self.mode,
            "brightness": self.brightness,
            "power": self.power,
            "warnings": self.warnings,
            "keysLit": self.keys.iter().filter(|k| **k != [0, 0, 0]).count(),
        })
    }
}

// ---- mock transport for tests and demo mode -------------------------------

#[derive(Debug, Default)]
pub struct MockState {
    pub commands: Vec<[u8; 8]>,
    pub rows: Vec<[u8; 65]>,
    // control=on(2), effect=user mode(0x33), speed=0, brightness=25, color=0, behaviour=0, save=0
    pub effect_state: [u8; 8],
    pub fw: [u8; 8],
    pub fail_queries: bool,
}

pub struct MockTransport {
    state: std::sync::Arc<std::sync::Mutex<MockState>>,
}

impl Default for MockTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl MockTransport {
    pub fn new() -> Self {
        MockTransport {
            state: std::sync::Arc::new(std::sync::Mutex::new(MockState {
                commands: Vec::new(),
                rows: Vec::new(),
                effect_state: [0, 0x02, 0x33, 0, 25, 0, 0, 0],
                fw: [0x80, 1, 2, 3, 1, 0, 0, 0],
                fail_queries: false,
            })),
        }
    }

    pub fn handle(&self) -> std::sync::Arc<std::sync::Mutex<MockState>> {
        self.state.clone()
    }

    pub fn with_effect_state(self, effect: u8, brightness: u8) -> Self {
        {
            let mut st = self.state.lock().unwrap();
            st.effect_state[2] = effect;
            st.effect_state[4] = brightness;
        }
        self
    }

    pub fn with_failing_queries(self) -> Self {
        self.state.lock().unwrap().fail_queries = true;
        self
    }
}

impl IteTransport for MockTransport {
    fn set_feature(&mut self, buf: &[u8; 8]) -> Result<()> {
        let mut st = self.state.lock().unwrap();
        st.commands.push(*buf);
        match buf[0] {
            0x08 => {
                if buf[1] == 0x01 {
                    st.effect_state[1] = 0x01;
                } else if buf[1] == 0x02 {
                    st.effect_state[1] = 0x02;
                    st.effect_state[2] = buf[2];
                    st.effect_state[3] = buf[3];
                    st.effect_state[4] = buf[4];
                    st.effect_state[5] = buf[5];
                    st.effect_state[6] = buf[6];
                }
            }
            0x09 if buf[1] == 0x02 => {
                st.effect_state[4] = buf[2];
            }
            _ => {}
        }
        Ok(())
    }

    fn get_feature(&mut self, buf: &mut [u8; 8]) -> Result<()> {
        let st = self.state.lock().unwrap();
        if st.fail_queries {
            return Err(Error::msg("mock query failure"));
        }
        let last = st.commands.last().copied().unwrap_or([0; 8]);
        *buf = match last[0] {
            0x80 => st.fw,
            0x88 => st.effect_state,
            _ => [0; 8],
        };
        Ok(())
    }

    fn write_row(&mut self, buf: &[u8; 65]) -> Result<()> {
        self.state.lock().unwrap().rows.push(*buf);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_backend() -> (IteBackend, std::sync::Arc<std::sync::Mutex<MockState>>) {
        let mock = MockTransport::new();
        let handle = mock.handle();
        (
            IteBackend::from_transport(Box::new(mock), "mock".into()),
            handle,
        )
    }

    #[test]
    fn encodes_rows_blue_green_red_layout() {
        let mut row = vec![[0u8; 3]; COLS];
        row[0] = [0x11, 0x22, 0x33];
        row[20] = [0x44, 0x55, 0x66];
        let buf = encode_row(&row);
        assert_eq!(buf[0], 0);
        assert_eq!(buf[1], 0x33); // blue of col 0
        assert_eq!(buf[1 + COLS], 0x22); // green of col 0
        assert_eq!(buf[1 + 2 * COLS], 0x11); // red of col 0
        assert_eq!(buf[1 + 20], 0x66);
        assert_eq!(buf[1 + COLS + 20], 0x55);
        assert_eq!(buf[1 + 2 * COLS + 20], 0x44);
        assert_eq!(buf[64], 0);
    }

    #[test]
    fn user_mode_writes_all_rows_with_requested_colors() {
        let (mut backend, handle) = mock_backend();
        backend.set_color(0, [10, 20, 30]).unwrap();
        let st = handle.lock().unwrap();
        assert!(st.commands.contains(&make_cmd(&[
            0x08,
            0x02,
            0x33,
            0,
            DEFAULT_BRIGHTNESS,
            0,
            0,
            0
        ])));
        for row in 0..ROWS as u8 {
            assert!(st.commands.contains(&make_cmd(&[0x16, 0, row])));
        }
        assert_eq!(st.rows.len(), ROWS);
        assert_eq!(st.rows[0][1], 30);
        assert_eq!(st.rows[0][1 + COLS], 20);
        assert_eq!(st.rows[0][1 + 2 * COLS], 10);
    }

    #[test]
    fn brightness_and_power_management() {
        let (mut backend, handle) = mock_backend();
        backend.set_brightness(0).unwrap();
        let st = backend.read_state().unwrap();
        assert!(!st.power);
        assert_eq!(st.brightness, 0);
        backend.set_brightness(40).unwrap();
        let st = backend.read_state().unwrap();
        assert!(st.power);
        assert_eq!(st.brightness, 40);
        let state = handle.lock().unwrap();
        assert!(state.commands.contains(&make_cmd(&[0x08, 0x01])));
        assert!(state
            .commands
            .iter()
            .any(|c| c[0] == 0x08 && c[1] == 0x02 && c[2] == 0x33 && c[4] == 40));
    }

    #[test]
    fn effects_program_palette_and_mode() {
        let (mut backend, handle) = mock_backend();
        backend.set_mode(5).unwrap(); // rainbow
        {
            let st = handle.lock().unwrap();
            let last = st.commands.last().unwrap();
            assert_eq!(last[0], 0x08);
            assert_eq!(last[2], 5);
        }
        assert_eq!(backend.read_state().unwrap().mode, Some(5));

        backend.set_mode(2).unwrap(); // breathe uses palette color 1
        let st = handle.lock().unwrap();
        assert!(st
            .commands
            .iter()
            .any(|c| c[0] == 0x14 && c[1] == 0 && c[2] == 1));
        assert_eq!(st.commands.last().unwrap()[5], 1);
        drop(st);
        assert!(backend.set_mode(77).is_err());
    }

    #[test]
    fn per_key_editing_and_matrix_validation() {
        let (mut backend, handle) = mock_backend();
        backend.set_key_color(2, 3, [1, 2, 3]).unwrap();
        let st = backend.read_state().unwrap();
        let keys = st.keys.unwrap();
        assert_eq!(keys.len(), MATRIX_LEN);
        assert_eq!(keys[2 * COLS + 3], [1, 2, 3]);
        assert_eq!(keys[0], [0, 0, 0]);
        assert!(backend.set_key_color(ROWS as u32, 0, [0, 0, 0]).is_err());
        assert!(backend.set_key_color(0, COLS as u32, [0, 0, 0]).is_err());
        assert!(handle.lock().unwrap().rows.len() >= ROWS);

        let matrix = vec![[9u8, 8, 7]; MATRIX_LEN];
        backend.set_key_matrix(&matrix).unwrap();
        assert_eq!(backend.read_state().unwrap().keys.unwrap()[42], [9, 8, 7]);
        assert!(backend.set_key_matrix(&[[0, 0, 0]; 3]).is_err());

        // Switching to per-key mode with an all-black matrix paints the default color.
        let (mut backend2, _handle2) = mock_backend();
        backend2.keys.fill([0, 0, 0]);
        backend2.set_mode(0).unwrap();
        assert_ne!(backend2.read_state().unwrap().keys.unwrap()[0], [0, 0, 0]);
    }

    #[test]
    fn queries_initial_device_state_and_tolerates_query_failure() {
        let mock = MockTransport::new().with_effect_state(3, 33);
        let backend = IteBackend::from_transport(Box::new(mock), "mock".into());
        let caps = backend.capabilities();
        assert!(caps.per_key);
        assert_eq!(caps.matrix_rows, ROWS);
        assert_eq!(caps.matrix_cols, COLS);
        assert_eq!(caps.brightness_levels, 50);
        assert_eq!(caps.modes.len(), 10);
        assert_eq!(backend.current_mode(), 3);
        assert_eq!(backend.current_brightness(), 33);

        let mock = MockTransport::new().with_failing_queries();
        let backend = IteBackend::from_transport(Box::new(mock), "mock".into());
        assert!(!backend.warnings.is_empty());
        assert_eq!(backend.current_mode(), 0);
    }

    #[test]
    fn finds_hidraw_devices_from_fake_sysfs() {
        let root = std::env::temp_dir().join(format!(
            "clevo-ite-scan-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&root);
        let uevent_dir = root.join("class/hidraw/hidraw3/device");
        fs::create_dir_all(&uevent_dir).unwrap();
        fs::write(
            uevent_dir.join("uevent"),
            "DRIVER=hid-generic\nHID_ID=0003:0000048D:00006004\n",
        )
        .unwrap();
        let dev2 = root.join("class/hidraw/hidraw5/device");
        fs::create_dir_all(&dev2).unwrap();
        fs::write(dev2.join("uevent"), "HID_ID=0003:00001234:00005678\n").unwrap();
        let found = find_hidraw_devices(&root);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, PathBuf::from("/dev/hidraw3"));
        fs::remove_dir_all(root).unwrap();
    }
}
