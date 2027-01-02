//! Rebuild only untouched OSC 133 previews from the original live capture.
use super::*;

impl TerminalApp {
    pub(in crate::app::openrouter_assistance) fn resize_command_preview(&mut self, id: TabId) {
        let Some(page) = self.openrouter_page(id) else {
            return;
        };
        if (page.comparison.is_some() || page.group_difference.is_some()) && page.turns.is_empty() {
            self.resize_comparison_preview(id);
            return;
        }
        let Some((pane, generation)) = page.terminal() else {
            return;
        };
        if page.redaction_pending() {
            return;
        }
        let Some((source, _)) = page.command_preview() else {
            return;
        };
        if source.focus.is_none() {
            return;
        }
        let link = CommandLink {
            generation,
            id: source.id,
        };
        let entry = self
            .analysis_source(pane, generation)
            .and_then(|(_, frame)| frame.command_for_link(link).cloned());
        if let Some(page) = self.openrouter_page(id) {
            page.fit_command_output(entry.as_deref());
        }
    }
}

impl PageState {
    // The original prompt can have a separate, independently edited quote.
    // After the first turn, only the staged command can change.
    fn command_preview(&mut self) -> Option<(&mut Source, &mut String)> {
        if self.turns.is_empty() {
            return Some((self.output_source.as_mut()?, &mut self.evidence));
        }
        match (&mut self.staged_output, &mut self.attachment) {
            (Some(CapturedOutput::Command(source)), Some(Attachment::Command(text))) => {
                Some((source, text))
            }
            _ => None,
        }
    }

    pub(in crate::app::openrouter_assistance) fn freeze_command_preview(&mut self) {
        if let Some((source, _)) = self.command_preview() {
            source.focus = None;
        }
    }

    pub(super) fn fit_command_output(&mut self, entry: Option<&wezterm_term::CompletedCommand>) {
        let offset = match self.command {
            Some(command::Line::Included(n)) => n,
            _ => 0,
        };
        let budget = self.input_limit.bytes().saturating_sub(offset);
        let Some((source, draft)) = self.command_preview() else {
            return;
        };
        let Some(focus) = source.focus else {
            return;
        };
        let Some(entry) = entry.filter(|entry| entry.id == source.id) else {
            self.status =
                Some("The original command is unavailable. Kept the current output.".into());
            return;
        };
        let Some(mut excerpt) =
            command_history::analysis_excerpt_with_budget(entry, Some(focus..focus), budget)
        else {
            self.status = Some(
                "No room for output. Remove the command line or raise the input limit.".into(),
            );
            return;
        };
        let Some(current) = draft.get(offset..) else {
            return;
        };
        if source.ordinal > 0 {
            *source = Source::result(entry.id, source.ordinal, &mut excerpt);
        } else {
            source.offsets = Arc::new(excerpt.offsets);
        }
        let text = excerpt.text.replace("\r\n", "\r").replace('\n', "\r");
        if current != text {
            draft.replace_range(offset.., &text);
            // Retire queued edits and the old native undo buffer.
            self.sequence += 1;
            self.review = None;
        }
    }
}
