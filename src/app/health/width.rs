use super::*;

use crate::app::sidebar_resize::{Divider, Motion, Side, THICKNESS};
const MIN_PANEL: f64 = 272.0;
const MIN_TERMINAL: f64 = 280.0;
const STEP: f64 = 64.0;
const NARROW: &str = "Narrow sidebar";
const WIDEN: &str = "Widen sidebar";
const RESET: &str = "Reset sidebar width";
const TRIAGE: &str = "Review Linux performance triage…";
const SPIKE: &str = "Pause on health spike…";

#[derive(Clone, Copy)]
pub enum Action {
    Drag(Motion),
    Narrow,
    Widen,
    Reset,
}

#[derive(Default)]
pub(super) struct Resize(Divider);

impl Resize {
    pub(super) fn close(&self) {
        self.0.cancel();
    }

    fn effective(&self, window: f64, saved: Option<u16>) -> f64 {
        fitted_width(window, self.0.preview(), saved)
    }

    fn update(
        &self,
        epoch: u64,
        action: Action,
        window: f64,
        saved: Option<u16>,
    ) -> Option<Option<u16>> {
        if epoch != self.0.epoch() {
            return None;
        }
        let width = self.effective(window, saved);
        let limits = limits(window);
        match action {
            Action::Drag(motion) => self
                .0
                .update(epoch, motion, Side::Right, width, limits)
                .map(Some),
            Action::Narrow if width - limits.0 >= 1.0 => {
                self.0.cancel();
                Some(Some(saved_width((width - STEP).max(limits.0))))
            }
            Action::Widen if limits.1 - width >= 1.0 => {
                self.0.cancel();
                Some(Some(saved_width((width + STEP).min(limits.1))))
            }
            Action::Reset => {
                self.0.cancel();
                Some(None)
            }
            _ => None,
        }
    }

    pub(super) fn menu(
        &self,
        window: f64,
        saved: Option<u16>,
        triage: Option<flame_graph::Connection>,
        spike: Option<flame_graph::Connection>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let (min, max) = limits(window);
        let width = self.effective(window, saved);
        View::component::<WidthMenu>(WidthMenuInput {
            epoch: self.0.epoch(),
            can_narrow: width - min >= 1.0,
            can_widen: max - width >= 1.0,
            can_reset: saved.is_some(),
            triage,
            spike,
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
    triage: Option<flame_graph::Connection>,
    spike: Option<flame_graph::Connection>,
    sender: LocalSender<Message>,
}

impl PartialEq for WidthMenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.epoch == other.epoch
            && self.can_narrow == other.can_narrow
            && self.can_widen == other.can_widen
            && self.can_reset == other.can_reset
            && self.triage == other.triage
            && self.spike == other.spike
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
        let label = "SSH Health options";
        let triage = input.triage;
        let spike = input.spike;
        let mut items = Vec::new();
        if spike.is_some() {
            items.push(MenuItem::item("spike", SPIKE));
        }
        if triage.is_some() {
            items.push(MenuItem::item("triage", TRIAGE));
        }
        if !items.is_empty() {
            items.push(MenuItem::separator("width"));
        }
        items.extend([
            command_menu_item("narrow", NARROW, input.can_narrow),
            command_menu_item("widen", WIDEN, input.can_widen),
            command_menu_item("reset", RESET, input.can_reset),
        ]);
        title_tools::button(label)
            .grid_column(3)
            .content(
                FontIcon::new()
                    .glyph("\u{e700}")
                    .tooltip_with(title_tools::below(label)),
            )
            .menu(Menu::new(
                items,
                self.0.callback(move |label: String| match label.as_str() {
                    SPIKE => spike.map_or(Message::ControlIdle, |source| {
                        Message::Health(super::Action::Spike(source, spike::Edit::Open))
                    }),
                    TRIAGE => triage.map_or(Message::ControlIdle, |source| {
                        Message::Health(super::Action::ReviewTriage(source))
                    }),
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
    let available = (window - THICKNESS).max(0.0);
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
            Some((
                THICKNESS,
                self.health
                    .resize
                    .0
                    .view(ctx, |epoch, motion| message(epoch, Action::Drag(motion))),
            )),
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
        let resize = Resize::default();
        assert_eq!(
            resize.update(0, Action::Drag(Motion::Press(600.0)), 1000.0, None),
            None
        );
        assert_eq!(
            resize.update(0, Action::Drag(Motion::Move(480.0)), 1000.0, None),
            None
        );
        assert_eq!(resize.effective(1000.0, None), 460.0);
        assert_eq!(
            resize.update(0, Action::Drag(Motion::Finish), 1000.0, None),
            Some(Some(460))
        );
        assert_eq!(
            resize.update(0, Action::Drag(Motion::Finish), 1000.0, None),
            None
        );

        resize.update(0, Action::Drag(Motion::Press(600.0)), 1000.0, Some(460));
        resize.close();
        assert_eq!(
            resize.update(0, Action::Drag(Motion::Move(400.0)), 1000.0, Some(460)),
            None
        );
        assert_eq!(
            resize.update(0, Action::Drag(Motion::Finish), 1000.0, Some(460)),
            None
        );
        assert_eq!(
            resize.update(1, Action::Widen, 1000.0, Some(460)),
            Some(Some(524))
        );
        assert_eq!(
            resize.update(resize.0.epoch(), Action::Reset, 1000.0, Some(460)),
            Some(None)
        );
    }
}
