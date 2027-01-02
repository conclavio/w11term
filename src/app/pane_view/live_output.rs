//! A way out of scrollback in the existing status strip. Nothing is sent to the shell.
use super::*;
use w11term::terminal::ScrollbackView;

impl TerminalApp {
    pub(super) fn live_output_view(&self, id: TabId, tab: &LiveTab) -> Option<ScrollbackView> {
        let frame = tab.session.frames.load();
        if frame.scroll_offset == 0
            || tab.error.is_some()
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
        frame.scrollback_view().filter(|view| view.top < view.live)
    }

    pub(in crate::app) fn jump_to_live(&self, id: TabId, offered: ScrollbackView) {
        if let Some(AppTab { page: Page::Terminal(tab), .. }) = self.tabs.get(id)
            && let Some(current) = self.live_output_view(id, tab)
            && current.same_screen(&offered)
            // Resolve the live edge in the worker, after any queued output.
            && tab.session.input.send(offered.scroll_to(None)).is_ok()
        {
            self.keyboard.focus_canvas();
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

pub(super) fn button(
    id: TabId,
    view: ScrollbackView,
    tab: &LiveTab,
    ctx: &ViewContext<TerminalApp>,
) -> Option<(View, f32)> {
    let (width, height, _) = tab.surface.area.get()?;
    if height < STATUS_HEIGHT {
        return None;
    }
    let rows = view.live.abs_diff(view.top);
    let (caption, width) = label(width, rows)?;
    let unit = if rows == 1 { "row" } else { "rows" };
    let detail = format!("{rows} {unit} below · Jump to live output");
    let button = title_tools::button("Jump to live output")
        .automation_help_text(&detail)
        .horizontal_alignment(HorizontalAlignment::Right)
        .vertical_alignment(VerticalAlignment::Bottom)
        .margin(Thickness::new(0., 0., 4., 2.))
        .min_width(0.)
        .min_height(0.)
        .width(width as f64)
        .height(f64::from(STATUS_HEIGHT - 4.))
        .on_click(ctx.callback(move |_| Message::JumpToLive(id, view)))
        .content(
            TextBlock::new()
                .font_size(12.)
                .foreground(Color::rgb(123, 202, 250))
                .text(caption),
        )
        .tooltip_with(Tooltip::text(detail));
    Some((button, width + 4.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footer_keeps_room_for_status_in_narrow_splits() {
        assert!(label(80., 100).is_none());
        assert_eq!(label(128., 100), Some(("↓".into(), 32.)));
        assert_eq!(label(360., 100), Some(("↓ Live · 100".into(), 108.)));
    }
}
