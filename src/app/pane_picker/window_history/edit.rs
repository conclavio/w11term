use super::*;
use w11term::session::{ClipboardPaste, PendingPaste};

pub(super) struct Editor {
    pub(super) token: Arc<()>,
    pub(super) draft: String,
    pub(super) error: Option<&'static str>,
    target: Selection,
}

impl Picker {
    pub(in crate::app::pane_picker) fn editing_history(&self) -> bool {
        self.window_history.editor.is_some()
    }

    pub(in crate::app::pane_picker) fn history_edit_view(
        &self,
        width: f64,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let editor = self.window_history.editor.as_ref()?;
        let pane = self.window_history.destination?.pane;
        let edit = editor.token.clone();
        let insert = edit.clone();
        let error = PendingPaste::edit_error(&editor.draft).or(editor.error);
        Some(Self::overlay(
            StackPanel::new().spacing(8.0).children((
                TextBlock::new().text(format!("Edit command for pane {pane}")),
                TextBox::new()
                    .element_ref(&self.input)
                    .automation_name("Edit recalled command")
                    .text(&editor.draft)
                    .on_text_changed(ctx.callback(move |text| {
                        Message::WindowHistory(Action::ChangeDraft(edit.clone(), text))
                    })),
                TextBlock::new()
                    .text(error.unwrap_or(
                        "Enter inserts the line without running it. Esc returns to the search.",
                    ))
                    .text_wrapping(TextWrapping::Wrap),
                Button::new()
                    .automation_name("Insert edited command")
                    .is_enabled(error.is_none())
                    .on_click(ctx.callback(move |_| {
                        Message::WindowHistory(Action::ConfirmDraft(insert.clone()))
                    }))
                    .content("Insert"),
            )),
            (width - 32.0).clamp(1.0, 740.0),
        ))
    }
}

impl TerminalApp {
    pub(in crate::app) fn edit_window_command(&mut self, ctx: &ComponentContext<Self>) {
        let Some(picker) = &self.picker else { return };
        if picker.mode != Mode::Commands(command_palette::Search::CommandHistory)
            || picker.editing_history()
            || picker.window_history.request.is_some()
        {
            return;
        }
        let Some((target, _)) = picker.selected_window_command() else {
            return;
        };
        if !self.history_result_available(target) {
            self.search_window_history(None, ctx);
            return;
        }
        let Ok((_, frames)) = self.history_recall_target(picker, target) else {
            return;
        };
        let frame = frames.load();
        let Some(line) = ClipboardPaste::recall_line(&frame, target.link) else {
            return;
        };
        self.picker.as_mut().unwrap().window_history.editor = Some(Editor {
            token: Arc::new(()),
            draft: line.to_owned(),
            error: None,
            target,
        });
        self.keyboard
            .set_picker(Some(PickerStage::EditHistoryCommand));
        self.focus_picker_input(0, ctx);
    }

    pub(in crate::app) fn confirm_command_edit(&self, ctx: &ComponentContext<Self>) {
        // A native text change and Enter can arrive in the same UI dispatch.
        // Let the field update the draft before validating that edit session.
        if let Some(editor) = self
            .picker
            .as_ref()
            .and_then(|p| p.window_history.editor.as_ref())
        {
            ctx.sender()
                .send(Message::WindowHistory(Action::ConfirmDraft(
                    editor.token.clone(),
                )));
        }
    }

    pub(in crate::app) fn finish_command_edit(
        &mut self,
        insert: bool,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let Some(mut editor) = picker.window_history.editor.take() else {
            return;
        };
        if !insert {
            let mode = picker.mode;
            self.set_picker_stage(mode);
            self.focus_picker_input(0, ctx);
            return;
        }
        // Editing keeps the result set still. Recheck both ends before queuing any bytes.
        let target = editor.target;
        let current = picker
            .selected_window_command()
            .is_some_and(|(selection, _)| selection == target);
        let error = if let Some(reason) = PendingPaste::edit_error(&editor.draft) {
            reason
        } else if !current || !self.history_result_available(target) {
            "The source command is no longer available. Return to the search."
        } else {
            match self.history_recall_target(self.picker.as_ref().unwrap(), target) {
                Ok((origin, frames)) => {
                    self.close_picker(ctx);
                    self.recall_history_text(origin, frames, target.link, Some(editor.draft), ctx);
                    return;
                }
                Err(reason) => reason,
            }
        };
        editor.error = Some(error);
        self.picker.as_mut().unwrap().window_history.editor = Some(editor);
        self.focus_picker_input(0, ctx);
    }
}
