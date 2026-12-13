//! One opt-in global shortcut per live top-level window. Never persisted.
use super::*;
use anyhow::{Context, ensure};
use w11term::shortcuts::Chord;

const FIRST: i32 = 0x57a0;
const SECOND: i32 = FIRST + 1;

#[derive(Clone, Copy)]
pub(super) struct Registration {
    id: i32,
    chord: Chord,
    modifiers: HOT_KEY_MODIFIERS,
}

impl Registration {
    fn new(id: i32, chord: Chord) -> anyhow::Result<Self> {
        ensure!(
            chord.key != VK_F12.0 as u32,
            "Windows reserves F12 for the debugger. Choose another key."
        );
        let mut modifiers = HOT_KEY_MODIFIERS(0);
        for (flag, native) in [
            (KeyModifiers::CTRL, MOD_CONTROL),
            (KeyModifiers::ALT, MOD_ALT),
            (KeyModifiers::SHIFT, MOD_SHIFT),
        ] {
            if chord.mods.contains(flag) {
                modifiers |= native;
            }
        }
        ensure!(
            modifiers.0.count_ones() >= 2
                || (chord
                    .mods
                    .intersects(KeyModifiers::CTRL | KeyModifiers::ALT)
                    && (0x70..=0x87).contains(&chord.key)),
            "Use two modifiers or a function key with Ctrl or Alt, such as Ctrl+Alt+F8."
        );
        Ok(Self {
            id,
            chord,
            modifiers,
        })
    }

    fn matches(self, id: WPARAM, keys: LPARAM) -> bool {
        let keys = keys.0 as u32;
        id.0 == self.id as usize
            && keys >> 16 == self.chord.key
            && keys & 0xffff & !MOD_NOREPEAT.0 == self.modifiers.0
    }

    fn unregister(self, hwnd: HWND) -> windows::core::Result<()> {
        unsafe { UnregisterHotKey(Some(hwnd), self.id) }
    }
}

impl KeyboardBridge {
    pub(crate) fn summon_chord(&self) -> Option<Chord> {
        self.scope.0.summon.get().map(|hotkey| hotkey.chord)
    }

    pub(crate) fn set_summon_chord(&self, desired: Option<Chord>) -> anyhow::Result<()> {
        if desired == self.summon_chord() {
            return Ok(());
        }
        let hwnd = self.hwnd().context("This window is not ready yet.")?;
        let current = self.scope.0.summon.get();
        // Claim the replacement first. A conflict must leave the old shortcut usable.
        let next = if let Some(chord) = desired {
            let id = if current.is_some_and(|old| old.id == FIRST) {
                SECOND
            } else {
                FIRST
            };
            let next = Registration::new(id, chord)?;
            unsafe { RegisterHotKey(Some(hwnd), id, next.modifiers | MOD_NOREPEAT, chord.key) }
                .with_context(|| {
                    format!(
                        "Windows could not register {chord}. Another window or app may be using it."
                    )
                })?;
            Some(next)
        } else {
            None
        };
        if let Some(old) = current
            && let Err(error) = old.unregister(hwnd)
        {
            if let Some(next) = next {
                let _ = next.unregister(hwnd);
            }
            return Err(error).context("Could not release the current window shortcut.");
        }
        self.scope.0.summon.set(next);
        Ok(())
    }
}

impl WindowScope {
    pub(super) fn release_summon(&self, hwnd: HWND) {
        if let Some(hotkey) = self.0.summon.take() {
            let _ = hotkey.unregister(hwnd);
        }
    }

    pub(in crate::input) fn handle_summon(&self, hwnd: HWND, id: WPARAM, keys: LPARAM) -> bool {
        if self.hwnd() != Some(hwnd)
            || !self
                .0
                .summon
                .get()
                .is_some_and(|hotkey| hotkey.matches(id, keys))
        {
            return false;
        }
        // ShowWindow can synchronously re-enter activation and size handlers.
        unsafe {
            if !IsWindowEnabled(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
                return true;
            }
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else if GetForegroundWindow() == hwnd {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
                return true;
            }
            let _ = SetForegroundWindow(hwnd);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_hotkeys_avoid_ordinary_keys_and_windows_f12() {
        for name in ["F8", "Shift+F8", "Ctrl+T", "Alt+Z", "Ctrl+Alt+F12"] {
            assert!(
                Registration::new(FIRST, name.parse().unwrap()).is_err(),
                "{name}"
            );
        }
        for name in ["Ctrl+Alt+F8", "Ctrl+F9", "Alt+F8", "Ctrl+Shift+Y"] {
            Registration::new(FIRST, name.parse().unwrap()).unwrap();
        }
    }

    #[test]
    fn stale_or_unrelated_hotkey_messages_do_not_toggle_the_window() {
        let hotkey = Registration::new(FIRST, "Ctrl+Alt+F8".parse().unwrap()).unwrap();
        let id = WPARAM(FIRST as usize);
        assert!(hotkey.matches(id, LPARAM(0x770003)));
        assert!(!hotkey.matches(WPARAM(SECOND as usize), LPARAM(0x770003)));
        assert!(!hotkey.matches(id, LPARAM(0x780003)));
        assert!(!hotkey.matches(id, LPARAM(0x770001)));
    }
}
