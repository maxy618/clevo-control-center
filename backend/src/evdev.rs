// SPDX-License-Identifier: GPL-2.0-or-later
//! Minimal evdev hotkey listener (Linux input event devices).
//!
//! The daemon runs as root, so it can read `/dev/input/event*` directly on any
//! display server (X11, Wayland, console) without desktop hotkey APIs.

use crate::app::{App, KeyPressResult};
use crate::hotkeys::ModifierState;
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::os::fd::{IntoRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const INPUT_DIR: &str = "/dev/input";
const EV_KEY: u16 = 1;
const EV_SYN: u16 = 0;
const SYN_DROPPED: u16 = 3;

struct DeviceState {
    fd: RawFd,
    mods: ModifierState,
}

fn scan_devices(devices: &mut HashMap<PathBuf, DeviceState>) {
    let Ok(rd) = fs::read_dir(INPUT_DIR) else {
        // No input devices (e.g. container). Avoid busy-looping.
        std::thread::sleep(Duration::from_millis(500));
        return;
    };
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for entry in rd.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("event") {
            continue;
        }
        let path = entry.path();
        seen.insert(path.clone());
        if devices.contains_key(&path) {
            continue;
        }
        let opened = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(&path);
        if let Ok(file) = opened {
            devices.insert(
                path,
                DeviceState {
                    fd: file.into_raw_fd(),
                    mods: ModifierState::new(),
                },
            );
        }
    }
    devices.retain(|path, dev| {
        let keep = seen.contains(path);
        if !keep {
            // SAFETY: fd was opened by us and is only closed here.
            unsafe { libc::close(dev.fd) };
        }
        keep
    });
}

/// Blocking hotkey loop. Runs in a dedicated thread for the daemon's lifetime.
pub fn run_evdev_listener(app: Arc<Mutex<App>>) {
    let mut devices: HashMap<PathBuf, DeviceState> = HashMap::new();
    loop {
        scan_devices(&mut devices);
        let mut paths: Vec<PathBuf> = devices.keys().cloned().collect();
        paths.sort();

        let mut fds: Vec<libc::pollfd> = paths
            .iter()
            .map(|p| libc::pollfd {
                fd: devices[p].fd,
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();

        // SAFETY: poll is called with a valid array pointer / length (may be 0).
        let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 250) };
        if rc <= 0 {
            continue;
        }

        let mut remove: Vec<PathBuf> = Vec::new();
        for (i, pfd) in fds.iter().enumerate() {
            if pfd.revents == 0 {
                continue;
            }
            let path = &paths[i];
            if pfd.revents & libc::POLLIN != 0 {
                let Some(dev) = devices.get_mut(path) else {
                    continue;
                };
                let mut dead = false;
                loop {
                    let mut ev: libc::input_event = unsafe { std::mem::zeroed() };
                    let size = std::mem::size_of::<libc::input_event>();
                    // SAFETY: reading into a properly sized input_event buffer.
                    let n =
                        unsafe { libc::read(dev.fd, &mut ev as *mut _ as *mut libc::c_void, size) };
                    if n == size as isize {
                        if ev.type_ == EV_SYN && ev.code == SYN_DROPPED {
                            dev.mods.reset();
                            continue;
                        }
                        if ev.type_ != EV_KEY {
                            continue;
                        }
                        let code = ev.code;
                        let value = ev.value;
                        if value == 2 {
                            // Key autorepeat: never re-trigger hotkeys.
                            continue;
                        }
                        if dev.mods.handle_key(code, value) {
                            continue;
                        }
                        if value == 1 {
                            let mods = dev.mods.modifiers();
                            let outcome = {
                                let mut guard = app.lock().unwrap_or_else(|p| p.into_inner());
                                guard.handle_key_press(code, &mods)
                            };
                            if let KeyPressResult::Action {
                                action,
                                result: Err(e),
                            } = outcome
                            {
                                eprintln!("clevo-ccd: hotkey action '{action}' failed: {e}");
                            }
                        }
                    } else if n == 0 {
                        dead = true;
                        break;
                    } else if n < 0 {
                        let err = std::io::Error::last_os_error();
                        match err.kind() {
                            std::io::ErrorKind::WouldBlock => break,
                            std::io::ErrorKind::Interrupted => continue,
                            _ => {
                                dead = true;
                                break;
                            }
                        }
                    } else {
                        break;
                    }
                }
                if dead {
                    remove.push(path.clone());
                }
            }
            if pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                remove.push(path.clone());
            }
        }
        for p in remove {
            if let Some(dev) = devices.remove(&p) {
                // SAFETY: fd is owned by this map entry and no longer polled.
                unsafe { libc::close(dev.fd) };
            }
        }
    }
}
