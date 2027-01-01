use super::*;
use command_palette::{Row, SavedCommandTarget};
use command_template::{Action, Form};
use w11term::saved_commands::Entry;

pub(super) struct Editor {
    ticket: Arc<()>,
    entry: Entry,
    target: SavedCommandTarget,
    form: Form,
    error: Option<String>,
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
        let preview = self.form.preview();
        let compose = if let Some(text) = &preview {
            let compose_ticket = ticket.clone();
            let offered = text.clone();
            app.saved_compose_button(
                self.target,
                &self.entry,
                text,
                move || Message::ComposeSavedCommandValues(compose_ticket.clone(), offered.clone()),
                ctx,
            )
        } else {
            View::empty()
        };
        let review = app.saved_check_button(
            self.target,
            &self.entry,
            "Review filled command in SSH scratchpad",
            preview.map(|text| {
                let review = ticket.clone();
                move || Message::ReviewSavedCommandValues(review.clone(), text.clone())
            }),
            ctx,
        );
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
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(4.0)
                    .children((compose, review)),
                move |action| Message::SavedCommandValues(ticket.clone(), action),
                ctx,
            ),
            self.error.as_deref().map_or_else(View::empty, |error| {
                TextBlock::new().text(error).text_wrapping(TextWrapping::Wrap).into()
            }),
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
    // Check the original template while the preview is still mounted. All
    // destinations must leave unsaved values recoverable after a library edit.
    pub(in crate::app) fn finish_saved_choice(
        &mut self,
        entry: &Entry,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        let Some(editor) = self.picker.as_mut().and_then(|p| p.saved_values.as_mut()) else {
            self.close_picker(ctx);
            return self.confirm_saved_command(entry);
        };
        if &editor.entry != entry {
            return false;
        }
        if let Some(error) = saved_commands::template_error(entry) {
            editor.error = Some(error);
            return false;
        }
        self.close_picker(ctx);
        true
    }

    pub(in crate::app) fn saved_compose_button(
        &self,
        target: SavedCommandTarget,
        entry: &Entry,
        text: &str,
        action: impl Fn() -> Message + 'static,
        ctx: &ViewContext<Self>,
    ) -> View {
        if !matches!(target, SavedCommandTarget::Pane(Some(_))) {
            return View::empty();
        }
        let reason = self.saved_draft_problem(target, text);
        title_tools::button(&format!("Compose {} in command draft", entry.name))
            .grid_column(1)
            .width(32.0)
            .height(32.0)
            .is_enabled(reason.is_none())
            .on_click(ctx.callback(move |_| action()))
            .content(FontIcon::new().glyph("\u{e70f}"))
            .tooltip_with(title_tools::below(
                reason.unwrap_or("Compose locally in this pane · F5"),
            ))
    }

    pub(in crate::app) fn compose_saved_values(
        &mut self,
        offer: Option<(Arc<()>, String)>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(editor) = self.picker.as_ref().and_then(|p| p.saved_values.as_ref()) else {
            return;
        };
        let SavedCommandTarget::Pane(Some(_)) = editor.target else {
            return;
        };
        let Some(text) = editor.form.preview() else {
            return;
        };
        // F5 takes the current preview. A queued click must still match its form and text.
        if let Some((ticket, offered)) = offer
            && (!Arc::ptr_eq(&ticket, &editor.ticket) || text != offered)
        {
            return;
        }
        let (target, entry) = (editor.target, editor.entry.clone());
        self.compose_palette_command(target, &entry, text, ctx);
    }

    pub(in crate::app) fn saved_check_button(
        &self,
        target: SavedCommandTarget,
        entry: &Entry,
        hint: &'static str,
        action: Option<impl Fn() -> Message + 'static>,
        ctx: &ViewContext<Self>,
    ) -> View {
        let SavedCommandTarget::Pane(Some(origin)) = target else {
            return View::empty();
        };
        if self
            .suggestion_source(Some((origin.pane, origin.connection)))
            .is_none()
        {
            return View::empty();
        }
        let reason = self.new_checks_problem(origin, 1);
        title_tools::button(&format!("Review {} in SSH scratchpad", entry.name))
            .grid_column(2)
            .width(32.0)
            .height(32.0)
            .is_enabled(action.is_some() && reason.is_none())
            .on_click(ctx.callback(move |_| action.as_ref().map_or(Message::ControlIdle, |f| f())))
            .content(FontIcon::new().glyph("\u{e768}"))
            .tooltip_with(title_tools::below(reason.unwrap_or(hint)))
    }

    pub(super) fn review_palette_command(
        &mut self,
        target: SavedCommandTarget,
        entry: &Entry,
        text: String,
        ctx: &ComponentContext<Self>,
    ) {
        let SavedCommandTarget::Pane(Some(origin)) = target else {
            return;
        };
        if !self.saved_command_target_ready(target)
            || self
                .suggestion_source(Some((origin.pane, origin.connection)))
                .is_none()
            || self.new_checks_problem(origin, 1).is_some()
        {
            return;
        }
        if self.finish_saved_choice(entry, ctx) {
            self.review_saved_checks(origin, &[text], ctx);
        }
    }

    pub(in crate::app) fn review_saved_values(
        &mut self,
        ticket: &Arc<()>,
        text: String,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(editor) = self
            .picker
            .as_ref()
            .and_then(|p| p.saved_values.as_ref())
            .filter(|editor| {
                Arc::ptr_eq(ticket, &editor.ticket) && editor.form.preview().as_ref() == Some(&text)
            })
        else {
            return;
        };
        let (target, entry) = (editor.target, editor.entry.clone());
        self.review_palette_command(target, &entry, text, ctx);
    }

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
            error: None,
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
                if !self.saved_command_target_ready(target) {
                    self.close_picker(ctx);
                    self.window_error = Some(
                        "Command destination changed. Reopen the palette and try again.".into(),
                    );
                    return;
                }
                if !self.finish_saved_choice(&entry, ctx) {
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
