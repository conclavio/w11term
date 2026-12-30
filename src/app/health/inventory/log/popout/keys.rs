//! Window-local accelerators. Detached readers have no terminal input target.
use super::*;
use crate::input::{BrowserButton, ReaderBinding};
use std::rc::Rc;
use windows_reactor::{AcceleratorKey as Key, AcceleratorModifiers as Mods};

#[derive(Default)]
pub(super) struct Bindings {
    pub(super) bootstrap: Option<String>,
    pub(super) navigation: Option<Rc<ReaderBinding>>,
    pub(super) filter: ElementRef<TextBox>,
    pub(super) entry_filter: ElementRef<TextBox>,
    pub(super) destination: ElementRef<TextBox>,
    accelerators: OnceCell<KeyAccelerators>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Filter,
    Destination,
    Jump,
    Next,
    Previous,
    Escape,
}

const SHORTCUTS: [(Key, Mods, Action); 6] = [
    (Key::F, Mods::Control, Action::Filter),
    (Key::G, Mods::Control, Action::Destination),
    (Key::Enter, Mods::Control, Action::Jump),
    (Key::F3, Mods::None, Action::Next),
    (Key::F3, Mods::Shift, Action::Previous),
    (Key::Escape, Mods::None, Action::Escape),
];

impl Bindings {
    pub(super) fn bind_navigation(&mut self, ctx: &ComponentContext<Reader>) {
        let Some(title) = self.bootstrap.take() else {
            return;
        };
        let sender = ctx.sender();
        self.navigation = ReaderBinding::bind(&title, move |button| {
            sender.send(Edit::Restore(match button {
                BrowserButton::Back => Travel::Back,
                BrowserButton::Forward => Travel::Forward,
            }));
        });
    }

    pub(super) fn accelerators(&self, ctx: &ViewContext<Reader>) -> KeyAccelerators {
        self.accelerators
            .get_or_init(|| {
                KeyAccelerators::new(SHORTCUTS.map(|(key, modifiers, action)| {
                    KeyAccelerator::new(
                        key,
                        modifiers,
                        ctx.callback(move |_| Edit::Shortcut(action)),
                    )
                }))
            })
            .clone()
    }
}

impl Reader {
    pub(super) fn shortcut(&mut self, action: Action) -> Option<Edit> {
        match action {
            Action::Filter => {
                let _ = self.keys.filter.request_focus();
                None
            }
            Action::Destination => {
                let _ = self.keys.destination.request_focus();
                None
            }
            Action::Jump => {
                (!self.jump.trim().is_empty() && self.pending.is_none()).then_some(Edit::Jump)
            }
            Action::Next | Action::Previous => {
                let count = self.page.filter.as_ref()?.len();
                if !self.ready() || count == 0 {
                    return None;
                }
                if self.page.context.is_none() {
                    return Some(Edit::ToggleContext);
                }
                let rank = self.page.first;
                Some(Edit::Page(if action == Action::Previous {
                    rank.checked_sub(1).unwrap_or(count - 1)
                } else {
                    (rank + 1) % count
                }))
            }
            Action::Escape if self.library.is_open() => {
                self.library.close();
                let _ = self.keys.filter.request_focus();
                None
            }
            Action::Escape
                if matches!(self.travel, Some(Travel::Visit)) && self.jump.is_empty() =>
            {
                // A saved query can be pending with no jump text to clear.
                self.pending = None;
                self.travel = None;
                None
            }
            Action::Escape if matches!(self.travel, Some(Travel::Visit)) => {
                Some(Edit::Destination(String::new()))
            }
            Action::Escape if self.page.context.is_some() && self.ready() => {
                Some(Edit::ToggleContext)
            }
            Action::Escape if !self.query.text.is_empty() => Some(Edit::Filter(String::new())),
            Action::Escape if !self.jump.is_empty() => Some(Edit::Destination(String::new())),
            Action::Escape => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_reader_chords_are_registered() {
        let lookup = |key, mods| {
            SHORTCUTS
                .iter()
                .find_map(|&(k, m, action)| (key == k && mods == m).then_some(action))
        };
        assert_eq!(lookup(Key::F, Mods::Control), Some(Action::Filter));
        assert_eq!(lookup(Key::G, Mods::Control), Some(Action::Destination));
        assert_eq!(lookup(Key::Enter, Mods::Control), Some(Action::Jump));
        assert_eq!(lookup(Key::F3, Mods::None), Some(Action::Next));
        assert_eq!(lookup(Key::F3, Mods::Shift), Some(Action::Previous));
        assert_eq!(lookup(Key::Escape, Mods::None), Some(Action::Escape));
        for key in [Key::F, Key::G, Key::Enter] {
            assert_eq!(lookup(key, Mods::None), None);
        }
    }
}
