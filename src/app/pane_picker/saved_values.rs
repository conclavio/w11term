use super::*;
use command_palette::{Row, SavedCommandTarget};
use command_template::{Action, Form};
use w11term::saved_commands::Entry;

pub(super) struct Editor {
    ticket: Arc<()>,
    entry: Entry,
    target: SavedCommandTarget,
    form: Form,
    text: ElementRef<TextBox>,
    option: ElementRef<ComboBox>,
}

impl Editor {
    pub(super) fn focus(&self, retry: impl Fn(Result<bool, FocusError>) + 'static) -> bool {
        if self.form.options_only() {
            self.option.request_focus_result(retry)
        } else {
            self.text.request_focus_result(retry)
        }
    }

    pub(super) fn view(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let ticket = self.ticket.clone();
        let label = match self.target {
            SavedCommandTarget::Pane(_) => "Insert into terminal",
            SavedCommandTarget::Group(_) => "Load into group draft",
        };
        let content = StackPanel::new().spacing(8.0).children((
            TextBlock::new()
                .font_size(18.0)
                .text(&self.entry.name)
                .text_wrapping(TextWrapping::Wrap),
            TextBlock::new()
                .text("Values are inserted verbatim. Check quoting in the preview. Nothing runs automatically.")
                .text_wrapping(TextWrapping::Wrap),
            self.form.view(
                &self.text,
                &self.option,
                label,
                move |action| Message::SavedCommandValues(ticket.clone(), action),
                ctx,
            ),
        ));
        Picker::overlay(
            ScrollViewer::new()
                .max_height((app.window_height - 112.0).max(80.0))
                .content(content),
            (app.width - 32.0).clamp(1.0, 660.0),
        )
    }
}

impl TerminalApp {
    pub(super) fn start_saved_command_values(&mut self, row: &Row, ctx: &ComponentContext<Self>) {
        let Some((target, entry)) = row.saved_command() else {
            return;
        };
        let Some(form) = Form::parse(&entry.text) else {
            return;
        };
        if !self.saved_command_target_ready(target) || !self.confirm_saved_command(entry) {
            self.close_picker(ctx);
            return;
        }
        let Some(picker) = &mut self.picker else {
            return;
        };
        picker.saved_values = Some(Editor {
            ticket: Arc::new(()),
            entry: entry.clone(),
            target,
            form,
            text: ElementRef::new(),
            option: ElementRef::new(),
        });
        self.keyboard
            .set_picker(Some(PickerStage::SavedCommandValues));
        self.focus_picker_input(0, ctx);
    }

    pub(in crate::app) fn edit_saved_command_values(
        &mut self,
        ticket: &Arc<()>,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(editor) = self
            .picker
            .as_mut()
            .and_then(|picker| picker.saved_values.as_mut())
            .filter(|editor| Arc::ptr_eq(ticket, &editor.ticket))
        else {
            return;
        };
        match action {
            Action::FillText(index, value) => editor.form.set_text(index, value),
            Action::FillOption(index, choice) => editor.form.set_option(index, choice),
            Action::CancelFill => self.cancel_picker(ctx),
            Action::ApplyFill(text) => {
                if editor.form.preview().as_ref() != Some(&text) {
                    return;
                }
                let (target, entry) = (editor.target, editor.entry.clone());
                self.close_picker(ctx);
                if !self.saved_command_target_ready(target) {
                    self.window_error = Some(
                        "Command destination changed. Reopen the palette and try again.".into(),
                    );
                    return;
                }
                // Compare the original saved line, never the substituted preview, to disk.
                if !self.confirm_saved_command(&entry) {
                    return;
                }
                match target {
                    SavedCommandTarget::Pane(Some(origin)) => {
                        self.paste_saved_text(origin, text, ctx)
                    }
                    SavedCommandTarget::Pane(None) => {}
                    SavedCommandTarget::Group(id) => self.load_group_command_draft(id, text),
                }
            }
        }
    }
}
