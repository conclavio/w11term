use super::*;

impl Picker {
    pub(super) fn output_match_controls(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let Some((selection, Some(_))) = self.selected_window_command() else {
            return View::empty();
        };
        let step = |label: &'static str, glyph: &'static str, previous, shortcut: &'static str| {
            let launch = self.launch.clone();
            title_tools::button(label)
                .is_enabled(self.window_history.request.is_none())
                .on_click(ctx.callback(move |_| {
                    Message::WindowHistory(Action::Step(launch.clone(), selection, previous))
                }))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(format!("{label} · {shortcut}")))
        };
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .children((
                step("Previous output match", "\u{e70e}", true, "Shift+F3"),
                step("Next output match", "\u{e70d}", false, "F3"),
            ))
    }
}

impl TerminalApp {
    pub(in crate::app) fn step_history_output(
        &mut self,
        previous: bool,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self.picker.as_ref() else {
            return;
        };
        let Some((target @ (pane, link), Some(hit))) = picker.selected_window_command() else {
            return;
        };
        if picker.window_history.request.is_some() {
            return;
        }
        let Some(command) = self.capture_output(OutputCapture { pane, link }) else {
            self.search_window_history(None, ctx);
            return;
        };
        let (_, terms) = Here::command_query(&picker.query, false);
        let query = terms.trim().to_owned();
        let state = &mut self.picker.as_mut().unwrap().window_history;
        let request = Arc::new(());
        let rejected = Message::WindowHistory(Action::Stepped(request.clone(), target, None));
        state.request = Some(request.clone());
        state.task = Some(ctx.spawn_background_with_rejection(
            move |cancel| {
                let result = command.output.as_deref().ok().and_then(|text| {
                    command_history::navigation::adjacent(text, &query, hit.range, previous, || {
                        cancel.is_cancelled()
                    })
                });
                Message::WindowHistory(Action::Stepped(request, target, result))
            },
            rejected,
        ));
    }

    pub(super) fn apply_history_hit(
        &mut self,
        target: Selection,
        hit: OutputHit,
        ctx: &ComponentContext<Self>,
    ) {
        let (pane, link) = target;
        let Some((current, Some(_))) = self
            .picker
            .as_ref()
            .and_then(Picker::selected_window_command)
        else {
            return;
        };
        if current != target {
            return;
        }
        if !self.history_result_available(pane, link) {
            self.search_window_history(None, ctx);
            return;
        }
        let Some(tab) = self.tab_for_pane(pane).and_then(|id| self.tabs.get(id)) else {
            return;
        };
        let Page::Terminal(live) = &tab.page else {
            return;
        };
        let frame = live.session.frames.load();
        let Some(command) = frame.command_for_link(link) else {
            return;
        };
        if !command
            .output
            .as_ref()
            .is_ok_and(|s| s.get(hit.range.clone()).is_some())
        {
            return;
        }
        let name = tab
            .pane_name()
            .map_or(tab.label.as_str(), |name| name.as_str());
        let origin = command_history::command_picker_origin(pane, &live.source, name);
        let picker = self.picker.as_mut().unwrap();
        let row = &mut picker.commands.rows[picker.selected];
        row.label = command_history::result_label(&origin, command, Some(&hit));
        row.id = command_palette::CommandId::OpenWindowCommand(pane, link, Some(Box::new(hit)));
    }
}
