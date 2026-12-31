// SPDX-License-Identifier: GPL-2.0-or-later
//! Modifier tracking and hotkey helpers shared by the evdev listener.

use crate::keymap::{modifier_of, Modifiers};

/// Tracks held modifier keys (with counts for left+right pairs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModifierState {
    ctrl: u8,
    alt: u8,
    shift: u8,
    meta: u8,
}

impl ModifierState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed an EV_KEY event. Returns `true` when the key was a modifier
    /// (and therefore should not be treated as a hotkey trigger).
    pub fn handle_key(&mut self, code: u16, value: i32) -> bool {
        let Some(kind) = modifier_of(code) else {
            return false;
        };
        let counter = match kind {
            "ctrl" => &mut self.ctrl,
            "alt" => &mut self.alt,
            "shift" => &mut self.shift,
            "meta" => &mut self.meta,
            _ => return true,
        };
        match value {
            1 => *counter = counter.saturating_add(1),
            0 => *counter = counter.saturating_sub(1),
            _ => {}
        }
        true
    }

    pub fn modifiers(&self) -> Modifiers {
        Modifiers {
            ctrl: self.ctrl > 0,
            alt: self.alt > 0,
            shift: self.shift > 0,
            meta: self.meta > 0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_LEFTCTRL: u16 = 0x1d;
    const KEY_RIGHTCTRL: u16 = 0x61;
    const KEY_LEFTSHIFT: u16 = 0x2a;
    const KEY_LEFTALT: u16 = 0x38;
    const KEY_LEFTMETA: u16 = 0x7d;

    #[test]
    fn tracks_left_right_and_release() {
        let mut st = ModifierState::new();
        assert!(st.handle_key(KEY_LEFTCTRL, 1));
        assert!(st.handle_key(KEY_RIGHTCTRL, 1));
        assert!(st.handle_key(KEY_LEFTSHIFT, 1));
        assert!(st.handle_key(KEY_LEFTALT, 1));
        assert!(st.handle_key(KEY_LEFTMETA, 1));
        assert_eq!(
            st.modifiers(),
            Modifiers {
                ctrl: true,
                alt: true,
                shift: true,
                meta: true
            }
        );
        assert!(st.handle_key(KEY_LEFTCTRL, 0));
        // Right ctrl is still held.
        assert!(st.modifiers().ctrl);
        assert!(st.handle_key(KEY_RIGHTCTRL, 0));
        assert!(!st.modifiers().ctrl);
        // Repeats do not change counts.
        assert!(st.handle_key(KEY_LEFTALT, 2));
        assert!(st.modifiers().alt);
        assert!(st.handle_key(KEY_LEFTALT, 0));
        assert!(!st.modifiers().alt);
        // Non-modifier key.
        assert!(!st.handle_key(0x3f, 1));
        st.reset();
        assert_eq!(st.modifiers(), Modifiers::default());
    }
}
