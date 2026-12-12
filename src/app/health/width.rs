use super::*;

const DIVIDER: f64 = 6.0;
const MIN_PANEL: f64 = 272.0;
const MIN_TERMINAL: f64 = 280.0;
const STEP: f64 = 64.0;
const NARROW: &str = "Narrow sidebar";
const WIDEN: &str = "Widen sidebar";
const RESET: &str = "Reset sidebar width";

#[derive(Clone, Copy)]
pub enum Action {
    Press(f64),
    Move(f64),
    Finish,
    Narrow,
    Widen,
    Reset,
}

#[derive(Clone, Copy)]
struct Drag {
    start_x: f64,
    start_width: f64,
    preview: Option<f64>,
}

#[derive(Default)]
pub(super) struct Resize {
    epoch: u64,
    drag: Rc<Cell<Option<Drag>>>,
}

impl Resize {
    pub(super) fn close(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.drag.set(None);
    }

    fn effective(&self, window: f64, saved: Option<u16>) -> f64 {
        fitted_width(window, self.drag.get().and_then(|drag| drag.preview), saved)
    }

    fn update(
        &self,
        epoch: u64,
        action: Action,
        window: f64,
        saved: Option<u16>,
    ) -> Option<Option<u16>> {
        if epoch != self.epoch {
            return None;
        }
        let width = self.effective(window, saved);
        let limits = limits(window);
        match action {
            Action::Press(start_x) if start_x.is_finite() && limits.0 < limits.1 => {
                self.drag.set(Some(Drag {
                    start_x,
                    start_width: width,
                    preview: None,
                }));
                None
            }
            Action::Move(x) if x.is_finite() => {
                if let Some(mut drag) = self.drag.get() {
                    let proposed = (drag.start_width + drag.start_x - x).clamp(limits.0, limits.1);
                    drag.preview = ((proposed - drag.start_width).abs() >= 1.0).then_some(proposed);
                    self.drag.set(Some(drag));
                }
                None
            }
            Action::Finish => self.drag.take().and_then(|drag| {
                drag.preview
                    .map(|width| Some(saved_width(width.clamp(limits.0, limits.1))))
            }),
            Action::Narrow if width - limits.0 >= 1.0 => {
                self.drag.set(None);
                Some(Some(saved_width((width - STEP).max(limits.0))))
            }
            Action::Widen if limits.1 - width >= 1.0 => {
                self.drag.set(None);
                Some(Some(saved_width((width + STEP).min(limits.1))))
            }
            Action::Reset => {
                self.drag.set(None);
                Some(None)
            }
            _ => None,
        }
    }

    fn divider(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let epoch = self.epoch;
        let drag = self.drag.clone();
        let sender = ctx.sender();
        Border::new()
            .background(Color::rgb(64, 65, 67))
            .pointer_cursor(windows_reactor::InputSystemCursorShape::SizeWestEast)
            .capture_pointer_on_press(true)
            .on_pointer_pressed(move |p: PointerEventInfo| {
                if p.is_left_button_pressed && p.capture_succeeded {
                    sender.send(message(epoch, Action::Press(p.window_x)));
                }
            })
            .on_pointer_moved({
                let sender = ctx.sender();
                move |p: PointerEventInfo| {
                    if p.is_left_button_pressed && drag.get().is_some() {
                        sender.send(message(epoch, Action::Move(p.window_x)));
                    }
                }
            })
            .on_pointer_released(ctx.callback(move |_| message(epoch, Action::Finish)))
            .on_pointer_capture_lost(ctx.callback(move |_| message(epoch, Action::Finish)))
            .on_pointer_canceled(ctx.callback(move |_| message(epoch, Action::Finish)))
            .into()
    }

    pub(super) fn menu(
        &self,
        window: f64,
        saved: Option<u16>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let (min, max) = limits(window);
        let width = self.effective(window, saved);
        View::component::<WidthMenu>(WidthMenuInput {
            epoch: self.epoch,
            can_narrow: width - min >= 1.0,
            can_widen: max - width >= 1.0,
            can_reset: saved.is_some(),
            sender: ctx.sender(),
        })
    }
}

struct WidthMenu(LocalSender<Message>);

#[derive(Clone)]
struct WidthMenuInput {
    epoch: u64,
    can_narrow: bool,
    can_widen: bool,
    can_reset: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for WidthMenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.epoch == other.epoch
            && self.can_narrow == other.can_narrow
            && self.can_widen == other.can_widen
            && self.can_reset == other.can_reset
    }
}

impl Component for WidthMenu {
    type Input = WidthMenuInput;
    type Message = ();

    fn create(input: &WidthMenuInput, _: &ComponentContext<Self>) -> Self {
        Self(input.sender.clone())
    }

    fn view(&self, input: &WidthMenuInput, _: &mut ViewContext<Self>) -> View {
        let epoch = input.epoch;
        let label = "SSH Health sidebar width";
        title_tools::button(label)
            .grid_column(3)
            .content(
                FontIcon::new()
                    .glyph("\u{e700}")
                    .tooltip_with(title_tools::below(label)),
            )
            .menu(Menu::new(
                [
                    command_menu_item("narrow", NARROW, input.can_narrow),
                    command_menu_item("widen", WIDEN, input.can_widen),
                    command_menu_item("reset", RESET, input.can_reset),
                ],
                self.0.callback(move |label: String| match label.as_str() {
                    NARROW => message(epoch, Action::Narrow),
                    WIDEN => message(epoch, Action::Widen),
                    RESET => message(epoch, Action::Reset),
                    _ => Message::ControlIdle,
                }),
            ))
    }
}

fn message(epoch: u64, action: Action) -> Message {
    Message::Health(super::Action::Resize(epoch, action))
}

fn limits(window: f64) -> (f64, f64) {
    let available = (window - DIVIDER).max(0.0);
    let terminal = MIN_TERMINAL.min(available / 2.0);
    let max = available - terminal;
    (MIN_PANEL.min(max), max)
}

fn fitted_width(window: f64, preview: Option<f64>, saved: Option<u16>) -> f64 {
    let (min, max) = limits(window);
    preview
        .or(saved.map(f64::from))
        .unwrap_or_else(|| (window * 0.34).clamp(MIN_PANEL, 420.0))
        .clamp(min, max)
}

fn saved_width(width: f64) -> u16 {
    width.round() as u16
}

impl TerminalApp {
    pub(super) fn resize_health(&mut self, epoch: u64, action: Action) {
        if !self.health.open || self.diagnostics_window_is_empty() {
            return;
        }
        let saved = self.appearance.read().unwrap().ssh_health_width;
        if let Some(next) = self
            .health
            .resize
            .update(epoch, action, self.workspace_width(), saved)
            && next != saved
        {
            let previous = self.appearance.read().unwrap().clone();
            let mut updated = previous.clone();
            updated.ssh_health_width = next;
            self.persist_preferences(&previous, &updated);
            self.appearance.write().unwrap().ssh_health_width = next;
        }
    }

    pub(in crate::app) fn with_health(&self, content: View, ctx: &ViewContext<Self>) -> View {
        let saved = self.appearance.read().unwrap().ssh_health_width;
        let width = self.health.resize.effective(self.workspace_width(), saved);
        self.sidebar_layout(
            content,
            "ssh-health",
            self.health_view(ctx),
            width,
            Some((DIVIDER, self.health.resize.divider(ctx))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_windows_clamp_saved_width_and_keep_room_for_the_shell() {
        assert_eq!(fitted_width(1000.0, None, None), 340.0);
        assert_eq!(fitted_width(1600.0, None, Some(800)), 800.0);
        assert_eq!(fitted_width(480.0, None, Some(800)), 237.0);
        assert_eq!(fitted_width(800.0, None, Some(800)), 514.0);
        assert_eq!(fitted_width(1600.0, None, Some(800)), 800.0);
    }

    #[test]
    fn saves_the_last_drag_position_once_and_drops_events_from_a_closed_sidebar() {
        let mut resize = Resize::default();
        assert_eq!(resize.update(0, Action::Press(600.0), 1000.0, None), None);
        assert_eq!(resize.update(0, Action::Move(480.0), 1000.0, None), None);
        assert_eq!(resize.effective(1000.0, None), 460.0);
        assert_eq!(
            resize.update(0, Action::Finish, 1000.0, None),
            Some(Some(460))
        );
        assert_eq!(resize.update(0, Action::Finish, 1000.0, None), None);

        resize.update(0, Action::Press(600.0), 1000.0, Some(460));
        resize.close();
        assert_eq!(
            resize.update(0, Action::Move(400.0), 1000.0, Some(460)),
            None
        );
        assert_eq!(resize.update(0, Action::Finish, 1000.0, Some(460)), None);
        assert_eq!(
            resize.update(1, Action::Widen, 1000.0, Some(460)),
            Some(Some(524))
        );
        assert_eq!(
            resize.update(1, Action::Reset, 1000.0, Some(460)),
            Some(None)
        );
    }
}
