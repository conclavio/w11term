use super::*;
use w11term::sftp::folder_check::{Criteria, SourcePolicy, write_policy};

static NEXT_EDITOR: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy)]
pub enum Field {
    Limit,
    Include,
    Exclude,
    Digests,
    ReferenceFolder,
    ReferenceDestination,
    CurrentFolder,
    CurrentDestination,
}

#[derive(Clone)]
pub enum Action {
    Mounted,
    Edit(Field, String),
    PinSources,
    Reset,
    Save,
    Saved(Result<Option<Arc<policy::Selection>>, String>),
    Back,
}

struct Draft {
    limit: String,
    include: String,
    exclude: String,
    digests: String,
    reference_folder: String,
    reference_destination: String,
    current_folder: String,
    current_destination: String,
}

impl Draft {
    fn new(criteria: &Criteria) -> Self {
        let paths = |paths: &BTreeSet<String>| {
            paths
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("\n")
        };
        let mut draft = Self {
            limit: criteria.max_changed_paths.to_string(),
            include: paths(&criteria.path_prefixes),
            exclude: paths(&criteria.exclude_path_prefixes),
            digests: paths(&criteria.require_matching_sha256),
            reference_folder: String::new(),
            reference_destination: String::new(),
            current_folder: String::new(),
            current_destination: String::new(),
        };
        draft.set_sources(&criteria.reference, &criteria.current);
        draft
    }

    fn set_sources(&mut self, reference: &SourcePolicy, current: &SourcePolicy) {
        self.reference_folder = reference.root.clone().unwrap_or_default();
        self.reference_destination = reference.destination.clone().unwrap_or_default();
        self.current_folder = current.root.clone().unwrap_or_default();
        self.current_destination = current.destination.clone().unwrap_or_default();
    }

    fn edit(&mut self, field: Field, value: String) {
        *match field {
            Field::Limit => &mut self.limit,
            Field::Include => &mut self.include,
            Field::Exclude => &mut self.exclude,
            Field::Digests => &mut self.digests,
            Field::ReferenceFolder => &mut self.reference_folder,
            Field::ReferenceDestination => &mut self.reference_destination,
            Field::CurrentFolder => &mut self.current_folder,
            Field::CurrentDestination => &mut self.current_destination,
        } = value;
    }

    fn criteria(&self) -> Result<Criteria> {
        let paths = |text: &str| {
            text.split(['\r', '\n'])
                .filter(|path| !path.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let optional = |value: &String| (!value.is_empty()).then(|| value.clone());
        let criteria = Criteria {
            max_changed_paths: self
                .limit
                .trim()
                .parse()
                .context("Enter a nonnegative whole number for the changed path limit")?,
            path_prefixes: paths(&self.include),
            exclude_path_prefixes: paths(&self.exclude),
            require_matching_sha256: paths(&self.digests),
            reference: SourcePolicy {
                root: optional(&self.reference_folder),
                destination: optional(&self.reference_destination),
            },
            current: SourcePolicy {
                root: optional(&self.current_folder),
                destination: optional(&self.current_destination),
            },
        };
        criteria.validate()?;
        Ok(criteria)
    }
}

pub(super) struct Panel {
    pub(super) id: u64,
    draft: Draft,
    sources: (SourcePolicy, SourcePolicy),
    mounted: bool,
    saving: bool,
    error: Option<String>,
}

pub(super) fn open_button(
    ticket: u64,
    enabled: bool,
    has_policy: bool,
    context: &ViewContext<TerminalApp>,
) -> View {
    Button::new()
        .is_enabled(enabled)
        .on_click(
            context.callback(move |_| {
                Message::SavedFolderComparison(super::Action::OpenEditor(ticket))
            }),
        )
        .content(if has_policy {
            "Edit policy…"
        } else {
            "New policy…"
        })
}

fn message(ticket: u64, id: u64, action: Action) -> Message {
    Message::SavedFolderComparison(super::Action::Editor(ticket, id, action))
}

impl Panel {
    pub(super) fn new(
        selected: Option<&policy::Selection>,
        sources: (SourcePolicy, SourcePolicy),
    ) -> Self {
        let draft = selected.map_or_else(
            || Draft::new(&Criteria::default()),
            |policy| Draft::new(&policy.criteria),
        );
        Self {
            id: NEXT_EDITOR.fetch_add(1, Ordering::Relaxed),
            draft,
            sources,
            mounted: false,
            saving: false,
            error: None,
        }
    }

    pub(super) fn saving(&self) -> bool {
        self.saving
    }

    pub(super) fn view(&self, ticket: u64, context: &ViewContext<TerminalApp>) -> View {
        let id = self.id;
        if !self.mounted {
            // Set AcceptsReturn before assigning the initial lists on WinUI mount.
            context.sender().send(message(ticket, id, Action::Mounted));
        }
        let ready = self.mounted && !self.saving;
        let draft = &self.draft;
        let mut fields = vec![KeyedView::new(
            "path-instructions",
            TextBlock::new()
                .text("Enter one relative SFTP path per line. Leave included paths empty to check the whole folder.")
                .text_wrapping(TextWrapping::Wrap),
        )];
        for (field, title, value, multiline) in [
            (Field::Limit, "Changed path limit", &draft.limit, false),
            (Field::Include, "Included paths", &draft.include, true),
            (Field::Exclude, "Excluded paths", &draft.exclude, true),
            (
                Field::Digests,
                "Required SHA-256 paths",
                &draft.digests,
                true,
            ),
            (
                Field::ReferenceFolder,
                "Expected reference folder",
                &draft.reference_folder,
                false,
            ),
            (
                Field::ReferenceDestination,
                "Expected reference SSH destination",
                &draft.reference_destination,
                false,
            ),
            (
                Field::CurrentFolder,
                "Expected current folder",
                &draft.current_folder,
                false,
            ),
            (
                Field::CurrentDestination,
                "Expected current SSH destination",
                &draft.current_destination,
                false,
            ),
        ] {
            let input = TextBox::new()
                .automation_name(title)
                .accepts_return(multiline)
                .text_wrapping(if multiline {
                    TextWrapping::Wrap
                } else {
                    TextWrapping::NoWrap
                })
                .is_enabled(ready)
                .text_optional((!multiline || self.mounted).then_some(value))
                .on_text_changed(
                    context.callback(move |text| message(ticket, id, Action::Edit(field, text))),
                );
            let input = if multiline {
                input.min_height(55.0).max_height(120.0)
            } else {
                input
            };
            fields.push(KeyedView::new(
                title,
                StackPanel::new().spacing(3.0).children((
                    TextBlock::new()
                        .text(title)
                        .text_wrapping(TextWrapping::Wrap),
                    input,
                )),
            ));
        }
        let mut rows = vec![
            KeyedView::new(
                "editor-title",
                TextBlock::new().font_size(18.0).text("Folder check policy"),
            ),
            KeyedView::new(
                "policy-fields",
                ScrollViewer::new()
                    .automation_name("Policy fields")
                    .max_height(315.0)
                    .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .content(StackPanel::new().spacing(8.0).keyed_children(fields)),
            ),
            KeyedView::new(
                "source-options",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        Button::new()
                            .is_enabled(ready)
                            .on_click(
                                context.callback(move |_| message(ticket, id, Action::PinSources)),
                            )
                            .content("Use displayed sources"),
                        Button::new()
                            .is_enabled(ready)
                            .on_click(context.callback(move |_| message(ticket, id, Action::Reset)))
                            .content("Reset policy"),
                    )),
            ),
            KeyedView::new(
                "save-and-back",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        Button::new()
                            .is_enabled(ready)
                            .style(ButtonStyle::Accent)
                            .on_click(context.callback(move |_| message(ticket, id, Action::Save)))
                            .content("Save policy as…"),
                        Button::new()
                            .is_enabled(!self.saving)
                            .on_click(context.callback(move |_| message(ticket, id, Action::Back)))
                            .content("Back"),
                    )),
            ),
        ];
        if let Some(error) = &self.error {
            rows.push(KeyedView::new(
                "policy-error",
                TextBlock::new()
                    .text(error)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        StackPanel::new()
            .min_width(290.0)
            .spacing(8.0)
            .keyed_children(rows)
    }

    pub(super) fn update(
        &mut self,
        ticket: u64,
        action: Action,
        context: &ComponentContext<TerminalApp>,
    ) -> Option<Arc<policy::Selection>> {
        if self.saving {
            if let Action::Saved(result) = action {
                self.saving = false;
                match result {
                    Ok(selection) => return selection,
                    Err(error) => {
                        self.error = Some(format!("Could not save the folder policy. {error}"))
                    }
                }
            }
            return None;
        }
        match action {
            Action::Mounted => self.mounted = true,
            Action::Edit(field, value) if self.mounted => {
                self.draft.edit(field, value);
                self.error = None;
            }
            Action::PinSources => self.draft.set_sources(&self.sources.0, &self.sources.1),
            Action::Reset => {
                self.draft = Draft::new(&Criteria::default());
                self.error = None;
            }
            Action::Save if self.mounted => {
                let criteria = match self.draft.criteria() {
                    Ok(criteria) => criteria,
                    Err(error) => {
                        self.error = Some(format!("{error:#}"));
                        return None;
                    }
                };
                let Some(owner) = crate::input::window().map(|window| window.0 as usize) else {
                    self.error = Some("The window is unavailable.".into());
                    return None;
                };
                self.saving = true;
                self.error = None;
                let id = self.id;
                let ready = move |result| message(ticket, id, Action::Saved(result));
                context.spawn_background_with_rejection(
                    move |_| {
                        let saved = comparison_export::save_as(
                            owner,
                            file_picker::Purpose::SaveFolderCheckPolicy,
                            |file| write_policy(criteria.clone(), file).map_err(Into::into),
                        )
                        .map(|file| {
                            file.map(|file| Arc::new(policy::Selection::new(&file, criteria)))
                        });
                        ready(saved.map_err(|error| format!("{error:#}")))
                    },
                    ready(Err("The policy writer is unavailable.".into())),
                );
            }
            _ => {}
        }
        None
    }
}
