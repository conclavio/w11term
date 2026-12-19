use super::*;
use clipboard_paste::Origin;
use w11term::{
    saved_commands::{Entry, valid_command_text},
    session::ClipboardPaste,
};

use crate::app::command_template as template;

pub(super) enum Destination {
    Terminal(Option<Origin>),
    Analysis(openrouter_assistance::ManualTarget),
    Review(openrouter_assistance::ExampleReview),
}

impl Destination {
    pub(super) fn origin(&self) -> Option<Origin> {
        match self {
            Self::Terminal(origin) => *origin,
            Self::Analysis(_) | Self::Review(_) => None,
        }
    }
}

pub enum Action {
    Edit(Key, usize, Option<Origin>),
    Text(String),
    Explain(Arc<str>),
    Attach(openrouter_assistance::ManualTarget, Arc<str>),
    UseInReview(openrouter_assistance::ExampleReview, Arc<str>),
    Insert(Origin),
    Cancel(Arc<str>),
    DiscardAndOpen(Arc<Lookup>, Arc<str>),
    StartSave,
    Name(String),
    Save,
    CancelSave,
    BeginFill,
    Fill(template::Action),
}

pub(super) struct Draft {
    pub(super) page: Key,
    pub(super) pending_manual: Option<Arc<Lookup>>,
    origin: Option<Origin>,
    text: Arc<str>,
    name: Option<String>,
    status: Option<String>,
    template: Option<template::Form>,
    filling: Option<template::Form>,
}

fn message(action: Action) -> Message {
    Message::CommandReference(super::Action::Example(action))
}

impl Draft {
    fn shareable(&self) -> bool {
        self.name.is_none() && self.filling.is_none() && valid_command_text(&self.text)
    }

    fn quote(&self, revision: &Arc<str>) -> Option<String> {
        (self.shareable() && Arc::ptr_eq(revision, &self.text))
            .then(|| format!("{} manual example\n{}", self.page.platform.1, self.text))
    }

    fn can_switch_to(&self, lookup: &Arc<Lookup>, revision: &Arc<str>) -> bool {
        self.pending_manual
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, lookup))
            && Arc::ptr_eq(&self.text, revision)
            && self.filling.is_none()
            && self.name.is_none()
    }

    fn reviewable(&self) -> bool {
        matches!(self.page.platform, LINUX | COMMON)
            && self.name.is_none()
            && self.filling.is_none()
            && ClipboardPaste::reviewable_line(&self.text)
    }

    fn insertion_target(&self, origin: Option<Origin>) -> Option<Origin> {
        self.origin.filter(|&target| {
            self.filling.is_none() && Some(target) == origin && catalog::insertable(&self.text)
        })
    }

    pub(super) fn focus_option(&self) -> bool {
        self.filling
            .as_ref()
            .is_some_and(template::Form::options_only)
    }

    pub(super) fn view(
        &self,
        destination: Destination,
        field: &ElementRef<TextBox>,
        option_field: &ElementRef<ComboBox>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if let Some(form) = &self.filling {
            return form.view(
                field,
                option_field,
                "Apply values",
                View::empty(),
                |action| message(Action::Fill(action)),
                ctx,
            );
        }
        let primary = match destination {
            Destination::Terminal(origin) => {
                let target = self.insertion_target(origin);
                Button::new()
                    .is_enabled(target.is_some())
                    .on_click(ctx.callback(move |_| {
                        target.map_or(Message::ControlIdle, |target| {
                            message(Action::Insert(target))
                        })
                    }))
                    .content("Insert into terminal")
            }
            Destination::Review(target) => {
                let revision = self.text.clone();
                Button::new()
                    .is_enabled(self.reviewable())
                    .on_click(ctx.callback(move |_| {
                        message(Action::UseInReview(target.clone(), revision.clone()))
                    }))
                    .content("Use in review")
                    .tooltip_with(title_tools::below(
                        "Replace the suggested SSH line for review, without sending it",
                    ))
            }
            Destination::Analysis(target) => {
                let revision = self.text.clone();
                Button::new()
                    .is_enabled(self.shareable())
                    .on_click(
                        ctx.callback(move |_| message(Action::Attach(target, revision.clone()))),
                    )
                    .content("Attach example")
                    .tooltip_with(title_tools::below(
                        "Add a copy to the current analysis draft",
                    ))
            }
        };
        let revision = self.text.clone();
        let end_edit = if let Some(lookup) = &self.pending_manual {
            let lookup = lookup.clone();
            Button::new()
                .automation_name(format!(
                    "Discard edit and open {} manual",
                    lookup.executable()
                ))
                .is_enabled(self.name.is_none())
                .on_click(ctx.callback(move |_| {
                    message(Action::DiscardAndOpen(lookup.clone(), revision.clone()))
                }))
                .content("Discard & open")
        } else {
            Button::new()
                .automation_name("Cancel edit")
                .on_click(ctx.callback(move |_| message(Action::Cancel(revision.clone()))))
                .content("Cancel edit")
        };
        let mut rows = vec![
            KeyedView::new(
                "text",
                TextBox::new()
                    .element_ref(field)
                    .automation_name("Edit command example")
                    .text(self.text.as_ref())
                    .on_text_changed(ctx.callback(|text| message(Action::Text(text)))),
            ),
            KeyedView::new(
                "actions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((primary, end_edit)),
            ),
        ];
        if let Some(lookup) = &self.pending_manual {
            let hint = if self.name.is_some() {
                "Finish saving or cancel the save before switching manuals."
            } else {
                "You can save this edit as a command before switching manuals."
            };
            rows.insert(
                0,
                KeyedView::new(
                    "pending-manual",
                    TextBlock::new()
                        .text(format!(
                            "Requested manual · {}\n{hint}",
                            lookup.executable()
                        ))
                        .text_wrapping(TextWrapping::Wrap),
                ),
            );
        }
        if let Some(name) = &self.name {
            rows.push(KeyedView::new(
                "save-name",
                saved_commands::name_form(
                    name,
                    ctx.callback(|name| message(Action::Name(name))),
                    ctx.callback(|_| message(Action::Save)),
                    ctx.callback(|_| message(Action::CancelSave)),
                ),
            ));
        } else {
            if self.template.is_some() {
                rows.push(KeyedView::new(
                    "fill",
                    Button::new()
                        .on_click(ctx.callback(|_| message(Action::BeginFill)))
                        .content("Fill placeholders…"),
                ));
            }
            let revision = self.text.clone();
            rows.push(KeyedView::new(
                "start-save",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        Button::new()
                            .is_enabled(valid_command_text(&self.text))
                            .on_click(ctx.callback(|_| message(Action::StartSave)))
                            .content("Save as command…"),
                        Button::new()
                            .automation_name("Ask about example")
                            .is_enabled(self.shareable())
                            .on_click(
                                ctx.callback(move |_| message(Action::Explain(revision.clone()))),
                            )
                            .content("Ask…")
                            .tooltip_with(title_tools::below(
                                "Explain this example in a new analysis",
                            )),
                    )),
            ));
        }
        if let Some(status) = &self.status {
            rows.push(KeyedView::new(
                "save-status",
                TextBlock::new()
                    .text(status)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        StackPanel::new().spacing(6.0).keyed_children(rows)
    }
}

impl TerminalApp {
    pub(super) fn reference_example_action(
        &mut self,
        action: Action,
        auto: Platform,
        origin: Option<Origin>,
        ctx: &ComponentContext<Self>,
    ) {
        let panel = &mut self.command_reference;
        if !panel.open || panel.subpanel_open() {
            return;
        }
        let selected = {
            let results = panel.results(panel.platform.unwrap_or(auto));
            panel.displayed_page(&results).cloned()
        };
        if let Action::Edit(key, index, target) = action {
            if Some(&key) == selected.as_ref()
                && let Some(example) = panel
                    .library
                    .as_ref()
                    .and_then(|library| library.catalog.page(&key))
                    .and_then(|page| page.examples.get(index))
            {
                panel.draft = Some(Draft {
                    page: key,
                    pending_manual: None,
                    origin: target.filter(|&target| Some(target) == origin),
                    text: example.command.as_str().into(),
                    name: None,
                    status: None,
                    template: template::Form::parse(&example.command),
                    filling: None,
                });
                panel.request_focus();
            }
            return;
        }
        let Some(draft) = panel
            .draft
            .as_mut()
            .filter(|draft| Some(&draft.page) == selected.as_ref())
        else {
            return;
        };
        match action {
            Action::Text(text) if draft.filling.is_none() => {
                let text: String = text.chars().take(4096).collect();
                if text != draft.text.as_ref() {
                    draft.text = text.into();
                    draft.status = None;
                    draft.template = None;
                }
            }
            Action::UseInReview(target, revision) => {
                if draft.reviewable()
                    && Arc::ptr_eq(&draft.text, &revision)
                    && self.use_example_in_review(target, revision)
                {
                    self.command_reference.draft = None;
                    self.command_reference.close();
                }
            }
            Action::Attach(target, revision) => {
                if let Some(quote) = draft.quote(&revision) {
                    self.attach_manual_example(target, quote);
                }
            }
            Action::Explain(revision) => {
                if let Some(quote) = draft.quote(&revision)
                    && !self.review_manual_example(quote, ctx)
                    && let Some(draft) = &mut self.command_reference.draft
                {
                    draft.status =
                        Some("Finish the open analysis action before starting another.".into());
                }
            }
            Action::Insert(target) if draft.insertion_target(origin) == Some(target) => {
                let text = draft.text.to_string();
                panel.draft = None;
                self.paste_saved_text(target, text, ctx);
            }
            Action::DiscardAndOpen(lookup, revision) if draft.can_switch_to(&lookup, &revision) => {
                panel.draft = None;
                self.open_recorded_reference((*lookup).clone(), ctx);
            }
            Action::Cancel(revision)
                if draft.pending_manual.is_none() && Arc::ptr_eq(&revision, &draft.text) =>
            {
                panel.draft = None;
            }
            Action::StartSave
                if draft.filling.is_none()
                    && draft.name.is_none()
                    && valid_command_text(&draft.text) =>
            {
                draft.name = Some(String::new());
                draft.status = None;
            }
            Action::Name(value) => {
                if let Some(name) = &mut draft.name
                    && *name != value
                {
                    *name = value;
                    draft.status = None;
                }
            }
            Action::Save => {
                let Some(name) = &draft.name else { return };
                let entry = Entry {
                    name: name.clone(),
                    text: draft.text.to_string(),
                };
                match saved_commands::create(entry) {
                    Ok(commands) => {
                        self.saved_commands = commands;
                        draft.status = Some(format!("Saved command {}", name.trim()));
                        draft.name = None;
                    }
                    Err(error) => draft.status = Some(format!("{error:#}")),
                }
            }
            Action::CancelSave => {
                draft.name = None;
                draft.status = None;
            }
            Action::BeginFill if draft.filling.is_none() && draft.name.is_none() => {
                if let Some(form) = &draft.template {
                    draft.filling = Some(form.clone());
                    panel.request_focus();
                }
            }
            Action::Fill(template::Action::FillText(index, text)) => {
                if let Some(form) = &mut draft.filling {
                    form.set_text(index, text);
                }
            }
            Action::Fill(template::Action::FillOption(index, choice)) => {
                if let Some(form) = &mut draft.filling {
                    form.set_option(index, choice);
                }
            }
            Action::Fill(template::Action::ApplyFill(text)) => {
                if draft
                    .filling
                    .as_ref()
                    .and_then(template::Form::preview)
                    .as_ref()
                    == Some(&text)
                {
                    draft.text = text.into();
                    draft.template = draft.filling.take();
                    draft.status = None;
                    panel.request_focus();
                }
            }
            Action::Fill(template::Action::CancelFill) if draft.filling.is_some() => {
                draft.filling = None;
                panel.request_focus();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_current_line_is_quoted_without_the_private_page_name() {
        let mut draft = Draft {
            pending_manual: None,
            page: Key {
                name: "private-page".into(),
                platform: WINDOWS,
            },
            origin: None,
            text: "Get-Process".into(),
            name: None,
            status: None,
            template: None,
            filling: None,
        };
        let old = draft.text.clone();
        assert_eq!(
            draft.quote(&old).as_deref(),
            Some("Windows manual example\nGet-Process")
        );
        draft.text = "Get-Process".into();
        assert!(draft.quote(&old).is_none());
        assert!(!draft.reviewable());
        draft.page.platform = COMMON;
        assert!(draft.reviewable());
        draft.page.platform = LINUX;
        draft.text = "ls\u{200e} -l".into();
        assert!(!draft.reviewable());
        draft.text = "one\ntwo".into();
        assert!(draft.quote(&draft.text).is_none());
    }

    #[test]
    fn a_cached_executable_page_cannot_be_edited_before_subcommand_resolution() {
        let key = Key {
            platform: COMMON,
            name: "git".into(),
        };
        let mut panel = Panel {
            loading: true,
            query: "git".into(),
            mode: SearchMode::PreferredExact,
            command_lookup: Lookup::new("git log -1", ManualShell::Unix, LINUX),
            cached: RefCell::new(Some(Search {
                query: "git".into(),
                mode: SearchMode::PreferredExact,
                platform: LINUX,
                fuzzy: false,
                results: vec![key.clone()],
            })),
            ..Default::default()
        };
        assert!(panel.results(LINUX).is_empty());
        panel.command_lookup = None;
        assert_eq!(&*panel.results(LINUX), &[key]);
    }

    #[test]
    fn switching_manuals_requires_the_current_lookup_and_visible_edit() {
        let request = || Arc::new(Lookup::new("hostname", ManualShell::Unix, LINUX).unwrap());
        let first = request();
        let mut draft = Draft {
            page: Key {
                name: "git-log".into(),
                platform: LINUX,
            },
            pending_manual: Some(first.clone()),
            origin: None,
            text: "git log".into(),
            name: None,
            status: None,
            template: None,
            filling: None,
        };
        let revision = draft.text.clone();
        assert!(draft.can_switch_to(&first, &revision));
        assert!(!draft.can_switch_to(&request(), &revision));
        draft.text = "git log".into();
        assert!(!draft.can_switch_to(&first, &revision));
        draft.name = Some("history".into());
        assert!(!draft.can_switch_to(&first, &draft.text));
        let mut panel = Panel {
            open: true,
            draft: Some(draft),
            ..Default::default()
        };
        panel.close();
        let draft = panel.draft.unwrap();
        assert!(draft.pending_manual.is_none());
        assert_eq!(&*draft.text, "git log");
        assert_eq!(draft.name.as_deref(), Some("history"));
    }

    #[test]
    fn hiding_reference_keeps_the_example_draft_and_its_page() {
        let page = Key {
            name: "grep".into(),
            platform: LINUX,
        };
        let mut panel = Panel {
            open: true,
            draft: Some(Draft {
                page: page.clone(),
                pending_manual: None,
                origin: None,
                text: "grep sample ./notes.txt".into(),
                name: Some("Find samples".into()),
                status: None,
                template: None,
                filling: None,
            }),
            ..Default::default()
        };
        panel.close();
        assert!(!panel.open);
        assert!(panel.has_work());
        let draft = panel.draft.as_ref().unwrap();
        assert_eq!(draft.text.as_ref(), "grep sample ./notes.txt");
        assert!(draft.quote(&draft.text).is_none());
        assert!(!draft.reviewable());
        assert_eq!(draft.name.as_deref(), Some("Find samples"));
        let other = [Key {
            name: "Select-String".into(),
            platform: WINDOWS,
        }];
        assert_eq!(panel.displayed_page(&other), Some(&page));
    }
}
