//! Local jump controls share the existing status strip. The navigation pair
//! stays on the right as the live-output button appears and disappears.
use super::*;
use w11term::terminal::ScrollbackView;

const PAIR_WIDTH: f32 = 56.;

#[derive(Clone, Copy, Debug)]
pub enum FooterJump {
    Back,
    Forward,
    Live,
}

pub(super) struct Footer {
    view: ScrollbackView,
    back: Option<usize>,
    forward: Option<usize>,
}

impl TerminalApp {
    pub(super) fn scrollback_footer(&self, id: TabId, tab: &LiveTab) -> Option<Footer> {
        if tab.error.is_some()
            || tab.find.open
            || self.tabs.active_id() != Some(id)
            || self.picker.is_some()
            || self.switcher.is_some()
            || !self.can_open_window_dialog()
            || !tab.find_available()
            || self.copy_mode.borrow().is_some()
            || self.hints.borrow().is_some()
            || tab.surface.scrollbar.interacting()
            || tab.remote_mouse.held.is_some()
            || tab.clicked_link.is_some()
            || tab.selection.borrow().as_ref().is_some_and(|s| s.dragging)
        {
            return None;
        }
        let frame = tab.session.frames.load();
        let view = frame.scrollback_view()?;
        let back = frame.history_destination(false);
        let forward = frame.history_destination(true);
        (view.top < view.live || back.is_some() || forward.is_some()).then_some(Footer {
            view,
            back,
            forward,
        })
    }

    pub(in crate::app) fn jump_in_scrollback(
        &self,
        id: TabId,
        offered: ScrollbackView,
        jump: FooterJump,
    ) {
        if let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get(id)
            && let Some(current) = self.scrollback_footer(id, tab)
            && current.view.same_screen(&offered)
        {
            let command = match jump {
                FooterJump::Live if current.view.top < current.view.live => offered.jump_to(None),
                FooterJump::Back if current.back.is_some() => Command::JumpHistory {
                    view: offered,
                    forward: false,
                },
                FooterJump::Forward if current.forward.is_some() => Command::JumpHistory {
                    view: offered,
                    forward: true,
                },
                _ => return,
            };
            if tab.session.input.send(command).is_ok() {
                self.keyboard.focus_canvas();
            }
        }
    }
}

fn label(width: f32, rows: usize) -> Option<(String, f32)> {
    if width >= 216.0 {
        Some((format!("↓ Live · {rows}"), 108.0))
    } else if width >= 112.0 {
        Some(("↓".into(), 32.0))
    } else {
        None
    }
}

fn layout(width: f32, rows: usize, history: bool) -> (Option<(String, f32)>, bool) {
    let pair = history && width >= 112. + PAIR_WIDTH;
    let live = if rows > 0 {
        label(if pair { width - PAIR_WIDTH } else { width }, rows)
    } else {
        None
    };
    (live, pair)
}

impl Footer {
    pub(super) fn buttons(
        self,
        id: TabId,
        tab: &LiveTab,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<(View, f32)> {
        let (width, height, _) = tab.surface.area.get()?;
        if height < STATUS_HEIGHT {
            return None;
        }
        let view = self.view;
        let rows = view.live.abs_diff(view.top);
        let (live, pair) = layout(width, rows, self.back.is_some() || self.forward.is_some());
        let reserved = if pair { PAIR_WIDTH } else { 0. };
        let mut controls = Vec::new();
        let mut inset = reserved + 4.;
        if let Some((caption, width)) = live {
            let unit = if rows == 1 { "row" } else { "rows" };
            let detail = format!("{rows} {unit} below · Jump to live output");
            let button = title_tools::button("Jump to live output")
                .automation_help_text(&detail)
                .min_width(0.)
                .min_height(0.)
                .width(width as f64)
                .height(f64::from(STATUS_HEIGHT - 4.))
                .on_click(
                    ctx.callback(move |_| Message::ScrollbackJump(id, view, FooterJump::Live)),
                )
                .content(
                    TextBlock::new()
                        .font_size(12.)
                        .foreground(Color::rgb(123, 202, 250))
                        .text(caption),
                )
                .tooltip_with(Tooltip::text(detail));
            controls.push(KeyedView::new("live", button));
            inset += width;
        }
        if pair {
            for (jump, name, glyph, destination) in [
                (FooterJump::Back, "Jump back in scrollback", "←", self.back),
                (
                    FooterJump::Forward,
                    "Jump forward in scrollback",
                    "→",
                    self.forward,
                ),
            ] {
                let help = match destination {
                    Some(0) => format!("{name} · Live output"),
                    Some(1) => format!("{name} · 1 row above live output"),
                    Some(rows) => format!("{name} · {rows} rows above live output"),
                    None => name.to_owned(),
                };
                let arrow = title_tools::button(name)
                    .automation_help_text(&help)
                    .min_width(0.)
                    .min_height(0.)
                    .width(f64::from(PAIR_WIDTH / 2.))
                    .height(f64::from(STATUS_HEIGHT - 4.))
                    .is_enabled(destination.is_some())
                    .on_click(ctx.callback(move |_| Message::ScrollbackJump(id, view, jump)))
                    .content(TextBlock::new().font_size(15.).text(glyph))
                    .tooltip_with(Tooltip::text(help));
                controls.push(KeyedView::new(name, arrow));
            }
        }
        if controls.is_empty() {
            return None;
        }
        Some((
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .horizontal_alignment(HorizontalAlignment::Right)
                .vertical_alignment(VerticalAlignment::Bottom)
                .margin(Thickness::new(0., 0., 4., 2.))
                .keyed_children(controls),
            inset,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_keep_their_space_at_the_live_edge_and_yield_to_live_in_narrow_splits() {
        assert_eq!(layout(320., 23, true), (label(264., 23), true));
        assert_eq!(layout(320., 0, true), (None, true));
        assert_eq!(layout(320., 0, false), (None, false));
        assert_eq!(layout(180., 23, true), (label(124., 23), true));
        assert_eq!(layout(130., 23, true), (label(130., 23), false));
        assert_eq!(layout(100., 23, true), (None, false));
    }

    #[test]
    fn footer_keeps_room_for_status_in_narrow_splits() {
        assert!(label(80., 100).is_none());
        assert_eq!(label(128., 100), Some(("↓".into(), 32.)));
        assert_eq!(label(360., 100), Some(("↓ Live · 100".into(), 108.)));
    }
}
