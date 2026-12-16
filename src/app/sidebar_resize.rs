//! Shared window-relative drag tracking for side and bottom panels.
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
    Bottom,
}

#[derive(Clone, Copy)]
struct Drag {
    origin: f64,
    initial_size: f64,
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
        size: f64,
        (min, max): (f64, f64),
    ) -> Option<u16> {
        if epoch != self.epoch() {
            return None;
        }
        match motion {
            Motion::Press(origin) if origin.is_finite() && min < max => {
                self.drag.set(Some(Drag {
                    origin,
                    initial_size: size,
                    preview: None,
                }));
            }
            Motion::Move(position) if position.is_finite() => {
                let mut drag = self.drag.get()?;
                let delta = match side {
                    Side::Left => position - drag.origin,
                    Side::Right | Side::Bottom => drag.origin - position,
                };
                let proposed = (drag.initial_size + delta).clamp(min, max);
                drag.preview = ((proposed - drag.initial_size).abs() >= 1.0).then_some(proposed);
                self.drag.set(Some(drag));
            }
            Motion::Finish => {
                let drag = self.drag.take()?;
                let final_size = drag.preview?.clamp(min, max);
                return ((final_size - drag.initial_size).abs() >= 1.0)
                    .then_some(final_size.round() as u16);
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
        self.oriented_view(ctx, message, false)
    }

    pub(super) fn bottom_view(
        &self,
        ctx: &ViewContext<TerminalApp>,
        message: fn(u64, Motion) -> Message,
    ) -> View {
        self.oriented_view(ctx, message, true)
    }

    fn oriented_view(
        &self,
        ctx: &ViewContext<TerminalApp>,
        message: fn(u64, Motion) -> Message,
        bottom: bool,
    ) -> View {
        use windows_reactor::InputSystemCursorShape as Cursor;
        let coordinate = move |p: &PointerEventInfo| if bottom { p.window_y } else { p.window_x };
        let epoch = self.epoch();
        let drag = self.drag.clone();
        let sender = ctx.sender();
        Border::new()
            .background(Color::rgb(64, 65, 67))
            .pointer_cursor(if bottom {
                Cursor::SizeNorthSouth
            } else {
                Cursor::SizeWestEast
            })
            .capture_pointer_on_press(true)
            .on_pointer_pressed(move |p: PointerEventInfo| {
                if p.is_left_button_pressed && p.capture_succeeded {
                    sender.send(message(epoch, Motion::Press(coordinate(&p))));
                }
            })
            .on_pointer_moved({
                let sender = ctx.sender();
                move |p: PointerEventInfo| {
                    if p.is_left_button_pressed && drag.get().is_some() {
                        sender.send(message(epoch, Motion::Move(coordinate(&p))));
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
    fn dragging_the_bottom_panel_up_increases_its_height() {
        let divider = Divider::default();
        let send = |motion| divider.update(0, motion, Side::Bottom, 320.0, (200.0, 460.0));
        send(Motion::Press(405.0));
        send(Motion::Move(301.0));
        assert_eq!(divider.preview(), Some(424.0));
        send(Motion::Move(100.0));
        assert_eq!(send(Motion::Finish), Some(460));
    }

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
