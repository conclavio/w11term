//! Shared window-relative drag tracking for the tab list and SSH Health.
use super::*;

pub(super) const THICKNESS: f64 = 6.0;

#[derive(Clone, Copy)]
pub enum Motion {
    Press(f64),
    Move(f64),
    Finish,
}

pub(super) enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy)]
struct Drag {
    start_x: f64,
    start_width: f64,
    preview: Option<f64>,
}

#[derive(Default)]
pub(super) struct Divider {
    epoch: Cell<u64>,
    drag: Rc<Cell<Option<Drag>>>,
}

impl Divider {
    pub(super) fn epoch(&self) -> u64 {
        self.epoch.get()
    }

    // Invalidate queued input when a sidebar disappears or a keyboard
    // command takes over a drag. Reopening the panel creates new callbacks.
    pub(super) fn cancel(&self) {
        self.epoch.set(self.epoch().wrapping_add(1));
        self.drag.set(None);
    }

    pub(super) fn preview(&self) -> Option<f64> {
        self.drag.get().and_then(|drag| drag.preview)
    }

    // Only the first release of a changed drag returns a value to persist.
    pub(super) fn update(
        &self,
        epoch: u64,
        motion: Motion,
        side: Side,
        width: f64,
        (min, max): (f64, f64),
    ) -> Option<u16> {
        if epoch != self.epoch() {
            return None;
        }
        match motion {
            Motion::Press(start_x) if start_x.is_finite() && min < max => {
                self.drag.set(Some(Drag {
                    start_x,
                    start_width: width,
                    preview: None,
                }));
            }
            Motion::Move(x) if x.is_finite() => {
                let mut drag = self.drag.get()?;
                let delta = match side {
                    Side::Left => x - drag.start_x,
                    Side::Right => drag.start_x - x,
                };
                let proposed = (drag.start_width + delta).clamp(min, max);
                drag.preview = ((proposed - drag.start_width).abs() >= 1.0).then_some(proposed);
                self.drag.set(Some(drag));
            }
            Motion::Finish => {
                let drag = self.drag.take()?;
                let final_width = drag.preview?.clamp(min, max);
                return ((final_width - drag.start_width).abs() >= 1.0)
                    .then_some(final_width.round() as u16);
            }
            _ => {}
        }
        None
    }

    pub(super) fn view(
        &self,
        ctx: &ViewContext<TerminalApp>,
        message: fn(u64, Motion) -> Message,
    ) -> View {
        let epoch = self.epoch();
        let drag = self.drag.clone();
        let sender = ctx.sender();
        Border::new()
            .background(Color::rgb(64, 65, 67))
            .pointer_cursor(windows_reactor::InputSystemCursorShape::SizeWestEast)
            .capture_pointer_on_press(true)
            .on_pointer_pressed(move |p: PointerEventInfo| {
                if p.is_left_button_pressed && p.capture_succeeded {
                    sender.send(message(epoch, Motion::Press(p.window_x)));
                }
            })
            .on_pointer_moved({
                let sender = ctx.sender();
                move |p: PointerEventInfo| {
                    if p.is_left_button_pressed && drag.get().is_some() {
                        sender.send(message(epoch, Motion::Move(p.window_x)));
                    }
                }
            })
            .on_pointer_released(ctx.callback(move |_| message(epoch, Motion::Finish)))
            .on_pointer_capture_lost(ctx.callback(move |_| message(epoch, Motion::Finish)))
            .on_pointer_canceled(ctx.callback(move |_| message(epoch, Motion::Finish)))
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn left_drag_previews_both_directions_and_saves_only_the_last_position() {
        let divider = Divider::default();
        let send = |motion| divider.update(0, motion, Side::Left, 240.0, (192.0, 400.0));
        assert_eq!(send(Motion::Press(237.0)), None);
        assert_eq!(send(Motion::Move(180.0)), None);
        assert_eq!(divider.preview(), Some(192.0));
        assert_eq!(send(Motion::Move(600.0)), None);
        assert_eq!(divider.preview(), Some(400.0));
        assert_eq!(send(Motion::Move(293.7)), None);
        assert_eq!(send(Motion::Finish), Some(297));
        assert_eq!(send(Motion::Finish), None);
        assert_eq!(divider.preview(), None);
    }

    #[test]
    fn returning_to_the_start_or_losing_the_panel_preserves_the_preferred_width() {
        let divider = Divider::default();
        let send = |motion| divider.update(0, motion, Side::Left, 260.0, (192.0, 260.0));
        send(Motion::Press(257.0));
        send(Motion::Move(210.0));
        send(Motion::Move(500.0));
        assert_eq!(send(Motion::Finish), None);
        send(Motion::Press(257.0));
        send(Motion::Move(210.0));
        divider.cancel();
        send(Motion::Press(257.0));
        send(Motion::Move(193.0));
        assert_eq!(divider.preview(), None);
        assert_eq!(send(Motion::Finish), None);
    }
}
