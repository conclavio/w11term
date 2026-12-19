//! Fill related checks together, then return to the ordinary editable SSH review.
use super::*;
use command_template::{Action, Form};

pub(super) struct Values {
    form: Form,
    text: ElementRef<TextBox>,
    option: ElementRef<ComboBox>,
}

impl Draft {
    fn template(&self) -> Option<Form> {
        Form::parse_lines(self.commands.iter().map(AsRef::as_ref))
    }

    pub(super) fn fill_button(&self, id: TabId, ctx: &ViewContext<TerminalApp>) -> View {
        if self.template().is_none() {
            return View::empty();
        }
        let ticket = self.ticket.clone();
        let commands = self.commands.clone();
        Button::new()
            .automation_name("Fill check placeholders")
            .on_click(
                ctx.callback(move |_| {
                    event(id, Edit::FillChecks(ticket.clone(), commands.clone()))
                }),
            )
            .content("Fill…")
            .tooltip_with(title_tools::below(
                "Fill shared values and review the checks",
            ))
    }

    pub(super) fn start_values(&mut self, ticket: Arc<()>, commands: &[Arc<str>]) {
        if Arc::ptr_eq(&ticket, &self.ticket)
            && choices::same_commands(commands, &self.commands)
            && let Some(form) = self.template()
        {
            self.ticket = Arc::new(());
            self.values = Some(Values {
                form,
                text: ElementRef::new(),
                option: ElementRef::new(),
            });
        }
    }

    pub(super) fn edit_values(&mut self, edit: Edit) {
        let Edit::CheckValue(ticket, action) = edit else {
            return;
        };
        let Some(values) = &mut self.values else {
            return;
        };
        if !Arc::ptr_eq(&ticket, &self.ticket) {
            return;
        }
        match action {
            Action::FillText(index, text) => return values.form.set_text(index, text),
            Action::FillOption(index, choice) => return values.form.set_option(index, choice),
            Action::CancelFill => {}
            Action::ApplyFill(preview) => {
                let Some(lines) = values.form.previews() else {
                    return;
                };
                if lines.len() != self.commands.len() || lines.join("\n") != preview {
                    return;
                }
                for (index, (command, line)) in self.commands.iter_mut().zip(lines).enumerate() {
                    if command.as_ref() != line {
                        self.previous[index] = Some(std::mem::replace(command, line.into()));
                    }
                }
            }
        }
        // Applying or canceling retires even an unchanged review and any queued Run.
        self.values = None;
        self.ticket = Arc::new(());
    }
}

impl Values {
    pub(super) fn view(&self, id: TabId, ctx: &ViewContext<TerminalApp>, draft: &Draft) -> View {
        let ticket = draft.ticket.clone();
        StackPanel::new().spacing(6.0).children((
            TextBlock::new()
                .font_weight(FontWeight::SEMI_BOLD)
                .text(format!("Fill checks for {}", draft.target.label))
                .text_wrapping(TextWrapping::Wrap),
            TextBlock::new()
                .text("Repeated names share one value. Check shell quoting before you run. Applying values only updates the drafts.")
                .text_wrapping(TextWrapping::Wrap),
            ScrollViewer::new().max_height(250.0).content(self.form.view(
                &self.text,
                &self.option,
                "Apply to checks",
                move |action| event(id, Edit::CheckValue(ticket.clone(), action)),
                ctx,
            )),
        ))
    }
}
