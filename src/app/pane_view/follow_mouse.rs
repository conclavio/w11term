//! Focus follows physical movement over a measured split. Hover and wheel
//! routing remain independent, including when panes are rearranged.
use super::*;

#[derive(Default)]
pub(in crate::app) struct MouseMotion(Option<(i32, i32)>);

impl MouseMotion {
    pub(in crate::app) fn at_cursor() -> Self {
        Self(crate::input::cursor_screen())
    }

    pub(in crate::app) fn observe(
        &mut self,
        screen: Option<(i32, i32)>,
        kind: MouseEventKind,
        pointer: &PointerEventInfo,
        modifiers: KeyModifiers,
    ) -> Option<(i32, i32)> {
        // WinUI may resend pointer events when a pane moves under a still
        // cursor. Compare screen pixels, never coordinates relative to a pane.
        let previous = std::mem::replace(&mut self.0, screen)?;
        let now = screen?;
        (now != previous
            && kind == MouseEventKind::Move
            && modifiers.is_empty()
            && !pointer.is_left_button_pressed
            && !pointer.is_middle_button_pressed
            && !pointer.is_right_button_pressed)
            .then_some(now)
    }
}

impl TerminalApp {
    pub(in crate::app) fn can_follow_pointer(&self, id: TabId, point: (i32, i32)) -> bool {
        if self.tabs.zoomed()
            || self.overlay_visible.get()
            || self.rotation_hover.is_some()
            || self.dividers.borrow().drag.is_some()
            || self.active_drawer().is_some()
            || self.broadcast_typing.is_some()
            || self.incoming.is_some()
            || self.outgoing.is_some()
            || self.clipboard.pending()
            || self.pane_drop.pending()
            || self.pending_directory_copy.is_some()
            || self.export.pending.is_some()
            || !self.can_open_window_dialog()
            || !self.paste_window_is_foreground()
        {
            return false;
        }
        let (Some(active), Some(next)) = (self.tabs.active(), self.tabs.get(id)) else {
            return false;
        };
        let (Page::Terminal(from), Page::Terminal(to)) = (&active.page, &next.page) else {
            return false;
        };
        if !self.keyboard.can_follow_mouse(&from.session.input)
            || ![from, to].into_iter().all(|pane| {
                pane.find_available()
                    && pane.error.is_none()
                    && !pane.dialog_open()
                    && !pane.find.open
                    && !pane.files.open
                    && !pane.files.awaiting_native_result()
                    && !pane.draft.insert_pending()
                    && pane.remote_mouse.held.is_none()
                    && pane.clicked_link.is_none()
                    && !pane.selection.borrow().as_ref().is_some_and(|s| s.dragging)
            })
        {
            return false;
        }
        // A queued move can outlive the arrangement or even the window it
        // was over. Require the same leaf to own this pixel right now.
        let (Some(layout), Some(client), Some(height)) = (
            &self.measured_layout,
            crate::input::terminal_pixel(point),
            crate::input::ime::client_height(),
        ) else {
            return false;
        };
        layout.contains(id, client, height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stationary_cursor_does_not_follow_layout_or_replay_a_blocked_move() {
        let mut motion = MouseMotion::default();
        let mut event = PointerEventInfo::default();
        let moved = MouseEventKind::Move;
        let none = KeyModifiers::NONE;
        let left = Some((-2000, 500));
        let right = Some((200, 500));
        assert_eq!(motion.observe(left, moved, &event, none), None);
        event.x = 350.0;
        assert_eq!(motion.observe(left, moved, &event, none), None);
        assert_eq!(motion.observe(right, moved, &event, none), right);
        assert_eq!(
            motion.observe(left, moved, &event, KeyModifiers::CTRL),
            None
        );
        assert_eq!(motion.observe(left, moved, &event, none), None);
        event.is_left_button_pressed = true;
        assert_eq!(motion.observe(right, moved, &event, none), None);
        event.is_left_button_pressed = false;
        assert_eq!(motion.observe(right, moved, &event, none), None);
        assert_eq!(
            motion.observe(left, MouseEventKind::Release, &event, none),
            None
        );
        assert_eq!(motion.observe(left, moved, &event, none), None);
        assert_eq!(motion.observe(None, moved, &event, none), None);
        assert_eq!(motion.observe(right, moved, &event, none), None);
        assert_eq!(motion.observe(left, moved, &event, none), left);
    }
}
