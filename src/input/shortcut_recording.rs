//! One-shot, window-local capture for the keyboard settings editor.
use super::*;
use std::{
    cell::Cell,
    rc::{Rc, Weak},
};
use w11term::shortcuts::Chord;

pub(crate) enum Recorded {
    Cancel,
    Key(anyhow::Result<String>),
}

/// Only the editor owns the result. Dropping a draft immediately disarms
/// capture, and a delayed notification can never populate another editor.
#[derive(Default)]
pub(crate) struct ShortcutRecording(Cell<Option<Recorded>>);

impl ShortcutRecording {
    pub(crate) fn take(&self) -> Option<Recorded> {
        self.0.take()
    }
}

#[derive(Default)]
pub(super) struct Recorder {
    editor: Weak<ShortcutRecording>,
    held: HashSet<KeySlot>,
    late: Option<KeySlot>,
}

impl Recorder {
    pub(super) fn reset_held(&mut self) {
        self.held.clear();
        self.late = None;
    }

    fn begin(&mut self) -> Rc<ShortcutRecording> {
        let editor = Rc::new(ShortcutRecording::default());
        self.editor = Rc::downgrade(&editor);
        editor
    }
}

impl KeyboardBridge {
    pub(crate) fn record_shortcut(&self) -> Option<Rc<ShortcutRecording>> {
        let _native = self.scope.enter();
        with_input_mut(|input| {
            let state = input.as_mut()?;
            if state.target.is_some() || state.modal || state.switcher || state.picker.is_some() {
                return None;
            }
            Some(state.recorder.begin())
        })
    }
}

impl State {
    fn finish_recording(&mut self, result: Recorded) {
        if let Some(editor) = std::mem::take(&mut self.recorder.editor).upgrade() {
            editor.0.set(Some(result));
            (self.shortcut)(Shortcut::RecordingReady);
        }
    }

    pub(super) fn cancel_recording(&mut self) {
        self.finish_recording(Recorded::Cancel);
    }

    pub(super) fn record_key(&mut self, message: &MSG, slot: KeySlot, vk: u32) -> bool {
        let recorder = &mut self.recorder;
        let listening = recorder.editor.strong_count() != 0;
        if !listening && recorder.held.is_empty() && recorder.late.is_none() {
            return false;
        }
        // Own the whole physical press even after the editor gets the result.
        match message.message {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if message.lParam.0 & (1 << 30) != 0 {
                    return listening || recorder.held.contains(&slot);
                }
                recorder.late = None;
                if !listening {
                    recorder.held.remove(&slot);
                    return false;
                }
                recorder.held.insert(slot);
                if !matches!(vk, 0xa0..=0xa5 | 0x5b | 0x5c) {
                    let mods = modifiers();
                    let right_alt = unsafe { GetKeyState(VK_RMENU.0 as i32) < 0 };
                    self.finish_recording(if vk == 0x1b && mods.is_empty() {
                        Recorded::Cancel
                    } else {
                        Recorded::Key(Chord::recorded_text(vk, mods, right_alt))
                    });
                }
                true
            }
            WM_KEYUP | WM_SYSKEYUP if recorder.held.remove(&slot) => {
                if slot.can_emit_char() {
                    recorder.late = Some(slot);
                }
                true
            }
            WM_CHAR | WM_SYSCHAR | WM_DEADCHAR | WM_SYSDEADCHAR => {
                let late = recorder.late.take() == Some(slot);
                listening || (slot.can_emit_char() && (late || recorder.held.contains(&slot)))
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    fn event(message: u32, key: usize, scan: u32, repeat: bool) -> MSG {
        MSG {
            message,
            wParam: WPARAM(key),
            lParam: LPARAM(((scan << 16) | (u32::from(repeat) << 30)) as isize),
            ..Default::default()
        }
    }

    #[test]
    fn recorded_keys_do_not_trigger_shortcuts_or_type_after_the_editor_closes() {
        let _keys = crate::input::tests::unmodified_keyboard();
        let _scope = WindowScope::default().enter();
        let calls = Rc::new(Cell::new(0));
        let count = calls.clone();
        let mut state = State::new(move |s| {
            assert_eq!(s, Shortcut::RecordingReady);
            count.set(count.get() + 1);
        });
        let editor = state.recorder.begin();
        assert!(state.handle(&event(WM_KEYDOWN, 0x10, 0x2a, false)));
        assert!(state.handle(&event(WM_KEYUP, 0x10, 0x2a, false)));
        assert!(state.handle(&event(WM_KEYDOWN, 0x7a, 0x57, true)));
        assert!(editor.take().is_none());
        assert!(state.handle(&event(WM_KEYDOWN, 0x7a, 0x57, false)));
        assert!(matches!(editor.take(), Some(Recorded::Key(Ok(key))) if key == "F11"));
        assert!(state.handle(&event(WM_KEYDOWN, 0x7a, 0x57, true)));
        assert!(state.handle(&event(WM_KEYUP, 0x7a, 0x57, false)));
        let next = state.recorder.begin();
        assert!(state.handle(&event(WM_SYSKEYDOWN, 0x41, 0x1e, false)));
        assert!(matches!(next.take(), Some(Recorded::Key(Ok(key))) if key == "A"));
        assert!(state.handle(&event(WM_SYSKEYUP, 0x41, 0x1e, false)));
        assert!(state.handle(&event(WM_SYSCHAR, 0x61, 0x1e, false)));
        assert!(!state.handle(&event(WM_CHAR, 0x61, 0x1e, false)));
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn escape_modal_and_dropped_editors_end_only_their_own_recording() {
        let _keys = crate::input::tests::unmodified_keyboard();
        let _scope = WindowScope::default().enter();
        let mut state = State::new(|s| assert_eq!(s, Shortcut::RecordingReady));
        let editor = state.recorder.begin();
        assert!(state.handle(&event(WM_KEYDOWN, 0x1b, 0, false)));
        assert!(matches!(editor.take(), Some(Recorded::Cancel)));
        assert!(state.handle(&event(WM_KEYUP, 0x1b, 0, false)));
        let next = state.recorder.begin();
        state.set_modal(true);
        assert!(matches!(next.take(), Some(Recorded::Cancel)));
        state.set_modal(false);
        drop(state.recorder.begin());
        assert!(!state.handle(&event(WM_KEYDOWN, 0x41, 0x1e, false)));
        assert!(editor.take().is_none());
        assert!(next.take().is_none());
    }
}
