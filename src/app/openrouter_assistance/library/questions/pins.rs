//! Saving a pin is a separate, local action. The open question is only a seed
//! for the editor. Saving, cancelling or deleting never changes the live draft.
use super::*;
use openrouter::questions::{self as store, Pin};

pub enum Command {
    Start,
    Name(String),
    Body(String),
    Save,
    Remove,
    Confirm,
    Back,
}

pub(super) struct Editor {
    original: Option<u64>,
    name: String,
    body: String,
    deleting: bool,
}

impl Editor {
    fn error(&self, pins: &[Pin]) -> Option<String> {
        let text = wire(&self.body);
        if text.len() > openrouter::MAX_INPUT {
            return Some(
                "Pinned questions are limited to 256 KiB. Shorten this copy to save it.".into(),
            );
        }
        store::check(pins, self.original, &self.name, &text)
            .err()
            .map(|error| error.to_string())
    }
}

fn send(id: TabId, ticket: &Arc<()>, command: Command) -> Message {
    event(id, Action::Pin(ticket.clone(), command))
}

impl Picker {
    pub(in crate::app::openrouter_assistance::library) fn sync_pins(&mut self, pins: Vec<Pin>) {
        self.rows.splice(
            ..self.pins.len(),
            pins.iter().map(|pin| Row {
                source: format!("Pinned · {}", approval_text_preview(&pin.name, 96)),
                text: pin.text.clone(),
            }),
        );
        self.pins = pins;
        self.editor = None;
        self.preview = None;
        self.input = Arc::new(());
        self.filter(String::new());
    }

    fn selected_text<'a>(&'a self, draft: &'a str) -> Cow<'a, str> {
        self.preview
            .map(|i| Cow::Borrowed(self.rows[i].text.as_str()))
            .unwrap_or_else(|| wire(draft))
    }

    pub(super) fn pin_button(
        &self,
        page: &PageState,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let seed = self.selected_text(&page.question);
        let pinned = self.pins.iter().any(|p| p.text == seed.as_ref());
        let label = if pinned {
            "Edit pinned question"
        } else if seed.trim().is_empty() {
            "New pinned question"
        } else if self.preview.is_some() {
            "Pin this question"
        } else {
            "Pin current question"
        };
        let ticket = self.ticket.clone();
        title_tools::button(label)
            .is_enabled(page.pending.is_none())
            .on_click(ctx.callback(move |_| send(id, &ticket, Command::Start)))
            .content(
                FontIcon::new()
                    .glyph(if pinned { "\u{e735}" } else { "\u{e734}" })
                    .tooltip_with(title_tools::below(label)),
            )
    }

    fn start_editor(&mut self, draft: &str) {
        let seed = self.selected_text(draft);
        let current = self.pins.iter().find(|p| p.text == seed.as_ref());
        self.editor = Some(Editor {
            original: current.map(|pin| pin.id),
            name: current.map(|pin| pin.name.clone()).unwrap_or_default(),
            body: seed.replace('\n', "\r"),
            deleting: false,
        });
        self.input = Arc::new(());
        self.ticket = Arc::new(());
    }

    pub(super) fn editor_fields(
        &self,
        editor: &Editor,
        page: &PageState,
        fields: &mut Vec<KeyedView>,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
    ) {
        let idle = page.pending.is_none();
        let button = |label: &str, enabled: bool, action: fn() -> Command| {
            let ticket = self.ticket.clone();
            Button::new()
                .is_enabled(idle && enabled)
                .on_click(ctx.callback(move |_| send(id, &ticket, action())))
                .content(label)
        };
        if editor.deleting {
            let Some(pin) = self.pins.iter().find(|pin| Some(pin.id) == editor.original) else {
                return;
            };
            fields.push(line("confirm",format!("Remove “{}” from pinned questions on this PC? Past conversations and your draft stay unchanged.",approval_text_preview(&pin.name,96))));
            fields.push(KeyedView::new(
                "actions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        button("Remove pin", true, || Command::Confirm),
                        button("Keep pin", true, || Command::Back),
                    )),
            ));
            return;
        }
        let name = self.input.clone();
        let body = self.input.clone();
        let error = editor.error(&self.pins);
        fields.push(line("scope","Save just the name and question with Windows protection on this PC. Check for credentials or host details first. Your current draft stays unchanged."));
        fields.push(KeyedView::new(
            "pin-name",
            TextBox::new()
                .automation_name("Pinned question name")
                .placeholder_text("Name")
                .text(&editor.name)
                .is_enabled(idle)
                .on_text_changed(ctx.callback(move |text| send(id, &name, Command::Name(text)))),
        ));
        fields.push(KeyedView::new(
            "pin-content",
            TextBox::new()
                .automation_name("Pinned question text")
                .placeholder_text("Question")
                .text(&editor.body)
                .is_enabled(idle)
                .accepts_return(true)
                .text_wrapping(TextWrapping::Wrap)
                .min_height(100.0)
                .max_height(280.0)
                .on_text_changed(ctx.callback(move |text| send(id, &body, Command::Body(text)))),
        ));
        if let Some(error) = &error {
            fields.push(line("reason", error));
        }
        fields.push(KeyedView::new(
            "actions",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    button("Save pinned question", error.is_none(), || Command::Save),
                    button("Cancel", true, || Command::Back),
                    if editor.original.is_some() {
                        button("Remove pin…", true, || Command::Remove)
                    } else {
                        View::empty()
                    },
                )),
        ));
    }
}

impl PageState {
    pub(in crate::app::openrouter_assistance::library) fn pin_action(
        &mut self,
        id: TabId,
        key: Arc<()>,
        action: Command,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let Panel::Questions(picker) = &mut self.library else {
            return;
        };
        if matches!(action, Command::Start)
            && picker.editor.is_none()
            && Arc::ptr_eq(&key, &picker.ticket)
        {
            picker.start_editor(&self.question);
            self.status = None;
            return;
        }
        let Some(editor) = &mut picker.editor else {
            return;
        };
        let editing = !editor.deleting && Arc::ptr_eq(&key, &picker.input);
        let (change, status) = match action {
            Command::Name(name) if editing && name != editor.name => {
                editor.name = name;
                picker.ticket = Arc::new(());
                self.status = None;
                return;
            }
            Command::Body(body) if editing && body != editor.body => {
                editor.body = body;
                picker.ticket = Arc::new(());
                self.status = None;
                return;
            }
            _ if !Arc::ptr_eq(&key, &picker.ticket) => return,
            Command::Back => {
                if editor.deleting {
                    editor.deleting = false;
                } else {
                    picker.editor = None;
                }
                picker.ticket = Arc::new(());
                picker.input = Arc::new(());
                self.status = None;
                return;
            }
            Command::Remove if !editor.deleting && editor.original.is_some() => {
                editor.deleting = true;
                picker.ticket = Arc::new(());
                self.status = None;
                return;
            }
            Command::Confirm if editor.deleting => {
                let Some(pin) = editor.original else {
                    return;
                };
                (store::Change::Remove(pin), "Question unpinned")
            }
            Command::Save if !editor.deleting => {
                let text = wire(&editor.body).into_owned();
                if store::check(&picker.pins, editor.original, &editor.name, &text).is_err() {
                    return;
                }
                (
                    store::Change::Save {
                        original: editor.original,
                        name: editor.name.clone(),
                        text,
                    },
                    "Pinned question saved on this PC",
                )
            }
            _ => return,
        };
        let (ticket, _) = self.begin("Updating pinned questions…", false);
        run(ctx, id, ticket, move |_| {
            Ok(Outcome::Library(Change::Pins(change.apply()?, status)))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_reusable_question_can_be_shortened_for_a_pin_without_changing_the_source() {
        let body = format!("{}\n雪", "x".repeat(openrouter::MAX_INPUT));
        let mut picker = Picker::new(&PageState::default());
        picker.loaded(vec![Row::new("Saved".into(), &body).unwrap()]);
        picker.preview = Some(0);
        picker.start_editor("keep the draft");
        let editor = picker.editor.as_mut().unwrap();
        assert!(editor.error(&[]).unwrap().contains("256 KiB"));
        editor.name = "Recheck".into();
        assert!(store::check(&[], None, &editor.name, &wire(&editor.body)).is_err());
        editor.body = format!("{}\r\n雪", "x".repeat(openrouter::MAX_INPUT - 4));
        assert_eq!(editor.error(&[]), None);
        assert_eq!(picker.rows[0].text, body);
    }
}
