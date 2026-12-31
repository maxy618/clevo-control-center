// SPDX-License-Identifier: GPL-2.0-or-later
//! Persistent daemon configuration: settings, hotkey bindings, profiles and the
//! last applied lighting state used for restore-on-boot / restore-on-resume.

use crate::error::{Error, Result};
use crate::keymap::{code_for_name, Modifiers};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub const MAX_PROFILE_NAME: usize = 48;
pub const MAX_BRIGHTNESS_LEVELS: u32 = 64;
pub const MAX_HOTKEYS: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub name: String,
    pub brightness: u32,
    #[serde(default)]
    pub colors: Vec<[u8; 3]>,
    #[serde(default)]
    pub mode: Option<u32>,
    /// Per-key RGB matrix for keyboards with a per-key controller.
    #[serde(default)]
    pub keys: Option<Vec<[u8; 3]>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PersistedState {
    pub brightness: u32,
    #[serde(default)]
    pub colors: Vec<[u8; 3]>,
    #[serde(default)]
    pub mode: Option<u32>,
    /// Per-key RGB matrix for keyboards with a per-key controller.
    #[serde(default)]
    pub keys: Option<Vec<[u8; 3]>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyBinding {
    pub action: String,
    pub key: String,
    #[serde(default)]
    pub modifiers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub restore_on_boot: bool,
    pub restore_on_resume: bool,
    pub hotkeys_enabled: bool,
    pub close_to_tray: bool,
    pub hotkeys: Vec<HotkeyBinding>,
    pub profiles: Vec<Profile>,
    pub last_state: Option<PersistedState>,
    pub last_brightness: Option<u32>,
}

pub fn default_hotkeys() -> Vec<HotkeyBinding> {
    vec![
        HotkeyBinding {
            action: "toggle".into(),
            key: "KEY_KBDILLUMTOGGLE".into(),
            modifiers: vec![],
        },
        HotkeyBinding {
            action: "brightness_up".into(),
            key: "KEY_KBDILLUMUP".into(),
            modifiers: vec![],
        },
        HotkeyBinding {
            action: "brightness_down".into(),
            key: "KEY_KBDILLUMDOWN".into(),
            modifiers: vec![],
        },
        HotkeyBinding {
            action: "next_mode".into(),
            key: "KEY_LIGHTS_TOGGLE".into(),
            modifiers: vec![],
        },
    ]
}

impl Default for Config {
    fn default() -> Self {
        Config {
            restore_on_boot: true,
            restore_on_resume: true,
            hotkeys_enabled: true,
            close_to_tray: false,
            hotkeys: default_hotkeys(),
            profiles: Vec::new(),
            last_state: None,
            last_brightness: None,
        }
    }
}

impl Config {
    /// Load configuration. Missing file yields defaults. A corrupt file is
    /// backed up to `<path>.bak` and defaults are returned with a warning.
    pub fn load(path: &Path) -> (Config, Vec<String>) {
        let mut warnings = Vec::new();
        match fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Config::default(), warnings),
            Err(e) => {
                warnings.push(format!("Could not read config {}: {e}", path.display()));
                (Config::default(), warnings)
            }
            Ok(text) => match serde_json::from_str::<Config>(&text) {
                Ok(cfg) => {
                    // Defend against hand-edited files with impossible values.
                    let mut cfg = cfg;
                    if cfg.hotkeys.len() > MAX_HOTKEYS {
                        warnings.push(format!(
                            "Config has too many hotkeys; keeping the first {MAX_HOTKEYS}"
                        ));
                        cfg.hotkeys.truncate(MAX_HOTKEYS);
                    }
                    (cfg, warnings)
                }
                Err(e) => {
                    let backup = path.with_extension("json.bak");
                    let _ = fs::copy(path, &backup);
                    warnings.push(format!(
                        "Config {} was invalid ({e}); backed up to {} and reset to defaults",
                        path.display(),
                        backup.display()
                    ));
                    (Config::default(), warnings)
                }
            },
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
            }
        }
        let data = serde_json::to_vec_pretty(self)
            .map_err(|e| Error::msg(format!("Could not serialize config: {e}")))?;
        let tmp = path.with_file_name(format!(
            ".{}.tmp",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("config.json")
        ));
        {
            let mut f = fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&tmp)
                .map_err(|e| Error::io(&tmp, e))?;
            f.write_all(&data).map_err(|e| Error::io(&tmp, e))?;
            f.sync_all().map_err(|e| Error::io(&tmp, e))?;
        }
        fs::rename(&tmp, path).map_err(|e| Error::io(path, e))?;
        Ok(())
    }
}

pub fn validate_profile_name(name: &str) -> Result<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(Error::invalid("Profile name cannot be empty"));
    }
    if trimmed.chars().count() > MAX_PROFILE_NAME {
        return Err(Error::invalid(format!(
            "Profile name cannot be longer than {MAX_PROFILE_NAME} characters"
        )));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(Error::invalid("Profile name contains control characters"));
    }
    Ok(trimmed.to_string())
}

pub fn is_valid_action(action: &str, profiles: &[Profile]) -> bool {
    if matches!(
        action,
        "toggle" | "brightness_up" | "brightness_down" | "next_mode" | "off"
    ) {
        return true;
    }
    if let Some(name) = action.strip_prefix("profile:") {
        return profiles.iter().any(|p| p.name == name);
    }
    false
}

/// Validate a full hotkey list. Rejects unknown keys/modifiers/actions,
/// duplicate key combinations and overly long lists.
pub fn validate_hotkeys(hotkeys: &[HotkeyBinding], profiles: &[Profile]) -> Result<()> {
    if hotkeys.len() > MAX_HOTKEYS {
        return Err(Error::invalid(format!(
            "Too many hotkeys (maximum {MAX_HOTKEYS})"
        )));
    }
    let mut seen: HashSet<(u16, Modifiers)> = HashSet::new();
    for hk in hotkeys {
        if !is_valid_action(&hk.action, profiles) {
            return Err(Error::invalid(format!(
                "Unknown hotkey action '{}'",
                hk.action
            )));
        }
        let Some(code) = code_for_name(&hk.key) else {
            return Err(Error::invalid(format!("Unknown key name '{}'", hk.key)));
        };
        let mods = Modifiers::from_names(&hk.modifiers).map_err(Error::invalid)?;
        if !seen.insert((code, mods)) {
            return Err(Error::invalid(format!(
                "Key combination {} is assigned more than once",
                hk.key
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!(
            "clevo-cc-cfg-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn defaults_are_sane() {
        let cfg = Config::default();
        assert!(cfg.restore_on_boot && cfg.restore_on_resume && cfg.hotkeys_enabled);
        assert!(!cfg.close_to_tray);
        assert_eq!(cfg.hotkeys.len(), 4);
        assert_eq!(cfg.hotkeys[0].key, "KEY_KBDILLUMTOGGLE");
        validate_hotkeys(&cfg.hotkeys, &[]).unwrap();
    }

    #[test]
    fn roundtrip_and_corrupt_backup() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("config.json");
        let mut cfg = Config::default();
        cfg.profiles.push(Profile {
            name: "Aurora".into(),
            brightness: 8,
            colors: vec![[0, 255, 255], [255, 0, 255], [255, 255, 0]],
            mode: Some(0),
            keys: None,
        });
        cfg.last_state = Some(PersistedState {
            brightness: 5,
            colors: vec![[1, 2, 3]],
            mode: Some(2),
            keys: None,
        });
        cfg.save(&path).unwrap();
        let (loaded, warnings) = Config::load(&path);
        assert!(warnings.is_empty());
        assert_eq!(loaded, cfg);

        fs::write(&path, "{ not json").unwrap();
        let (loaded, warnings) = Config::load(&path);
        assert_eq!(loaded, Config::default());
        assert_eq!(warnings.len(), 1);
        assert!(dir.join("config.json.bak").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_fields_use_defaults_but_present_empty_hotkeys_stay_empty() {
        let dir = temp_dir("partial");
        let path = dir.join("config.json");
        fs::write(&path, r#"{"closeToTray":true,"hotkeys":[]}"#).unwrap();
        let (cfg, warnings) = Config::load(&path);
        assert!(warnings.is_empty());
        assert!(cfg.close_to_tray);
        assert!(cfg.restore_on_boot);
        assert!(cfg.hotkeys.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hotkey_validation_rejects_bad_entries() {
        let bad_key = vec![HotkeyBinding {
            action: "toggle".into(),
            key: "KEY_NOT_A_KEY".into(),
            modifiers: vec![],
        }];
        assert!(validate_hotkeys(&bad_key, &[]).is_err());

        let bad_action = vec![HotkeyBinding {
            action: "explode".into(),
            key: "KEY_F5".into(),
            modifiers: vec![],
        }];
        assert!(validate_hotkeys(&bad_action, &[]).is_err());

        let profile_action = vec![HotkeyBinding {
            action: "profile:Aurora".into(),
            key: "KEY_F5".into(),
            modifiers: vec!["ctrl".into()],
        }];
        assert!(validate_hotkeys(&profile_action, &[]).is_err());
        let profiles = vec![Profile {
            name: "Aurora".into(),
            brightness: 5,
            colors: vec![],
            mode: None,
            keys: None,
        }];
        validate_hotkeys(&profile_action, &profiles).unwrap();

        let dup = vec![
            HotkeyBinding {
                action: "toggle".into(),
                key: "KEY_F5".into(),
                modifiers: vec!["ctrl".into(), "alt".into()],
            },
            HotkeyBinding {
                action: "off".into(),
                key: "KEY_F5".into(),
                modifiers: vec!["alt".into(), "ctrl".into()],
            },
        ];
        assert!(validate_hotkeys(&dup, &[]).is_err());
    }
}
