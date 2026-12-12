use super::*;
use w11term::ssh::health::log_snapshot::bookmarks::{
    Change, Digest, Entries, LABEL_LIMIT, Source, Store, portable::Imported,
};

const PAGE_SIZE: usize = 8;
const IMPORT: &str = "Import bookmarks…";
const EXPORT: &str = "Export bookmarks…";

#[derive(Clone)]
pub enum Action {
    Expand(bool),
    Page(bool),
    Edit(usize),
    Name(String),
    Save,
    Remove,
    Back,
    Open(usize),
    Updated(Result<Entries, String>),
    Import,
    Imported(Result<Option<Imported>, String>),
}

struct Edit {
    line: usize,
    label: String,
}

pub(super) struct State {
    digest: Digest,
    source: Option<Source>,
    entries: Entries,
    expanded: bool,
    page: usize,
    edit: Option<Edit>,
    saving: bool,
    feedback: Option<String>,
}

fn send(visit: Arc<()>, action: Action) -> Message {
    message(super::super::Action::Document(
        visit,
        super::Action::Bookmark(action),
    ))
}

fn current_line(document: &Document) -> Option<usize> {
    document
        .copyable_line()
        .map(|line| document.snapshot.first + line + 1)
}

impl State {
    pub(super) fn load(digest: Digest, source: Option<Source>) -> Self {
        let (entries, feedback) =
            match Store::user().and_then(|store| store.open(&digest, source.as_ref())) {
                Ok(entries) => (entries, None),
                Err(error) => (Entries::new(), Some(format!("{error:#}"))),
            };
        Self {
            digest,
            source,
            entries,
            expanded: false,
            page: 0,
            edit: None,
            saving: false,
            feedback,
        }
    }

    pub(super) fn archive(
        &self,
    ) -> Option<(
        &std::path::Path,
        w11term::ssh::health::log_snapshot::archive::Side,
    )> {
        let source = self.source.as_ref()?;
        Some((&source.path, source.side?))
    }

    fn page_count(&self) -> usize {
        self.entries.len().div_ceil(PAGE_SIZE).max(1)
    }

    pub(super) fn export_entries(&self) -> Option<(Digest, Entries)> {
        (!self.saving && !self.entries.is_empty()).then(|| (self.digest, self.entries.clone()))
    }

    pub(super) fn update(
        &mut self,
        action: Action,
        document: &mut Document,
        export_idle: bool,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        match action {
            Action::Expand(expanded) => self.expanded = expanded,
            Action::Page(next) if next && self.page + 1 < self.page_count() => self.page += 1,
            Action::Page(false) => self.page = self.page.saturating_sub(1),
            Action::Edit(line) if !self.saving && current_line(document) == Some(line) => {
                let label = self.entries.get(&line).cloned().unwrap_or_default();
                self.edit = Some(Edit { line, label });
            }
            Action::Name(label) if !self.saving => {
                if let Some(edit) = &mut self.edit {
                    edit.label = label;
                }
            }
            Action::Save if !self.saving => {
                if let Some(edit) = &self.edit {
                    self.write(
                        Change::Save {
                            line: edit.line,
                            label: edit.label.clone(),
                        },
                        document.visit.clone(),
                        ctx,
                    );
                }
            }
            Action::Remove if !self.saving => {
                if let Some(edit) = &self.edit {
                    self.write(
                        Change::Remove { line: edit.line },
                        document.visit.clone(),
                        ctx,
                    );
                }
            }
            Action::Back if !self.saving => self.edit = None,
            Action::Open(number)
                if self.entries.contains_key(&number)
                    && document.search.is_none()
                    && document.page_request.is_none() =>
            {
                match log_text::original_line_index(
                    Some(number),
                    document.snapshot.first,
                    document.snapshot.len(),
                ) {
                    Ok(line) => {
                        self.expanded = false;
                        document.results.visible = false;
                        document.show_line(line, ctx);
                        document.page_view.take();
                        document.copy_status = None;
                    }
                    Err(error) => self.feedback = Some(error),
                }
            }
            Action::Updated(result) if self.saving => {
                self.saving = false;
                match result {
                    Ok(entries) => {
                        self.entries = entries;
                        let saved = self.edit.as_ref().and_then(|edit| {
                            self.entries.keys().position(|line| *line == edit.line)
                        });
                        self.page = saved.map_or_else(
                            || self.page.min(self.page_count() - 1),
                            |index| index / PAGE_SIZE,
                        );
                        self.edit = None;
                    }
                    Err(error) => self.feedback = Some(error),
                }
            }
            Action::Import if !self.saving && export_idle && document.snapshot.len() != 0 => {
                self.import(document, ctx);
            }
            Action::Imported(result) if self.saving => {
                self.saving = false;
                match result {
                    Ok(Some(imported)) => {
                        self.feedback = Some(format!(
                            "Imported {} · Already matched {} · Local labels kept {}",
                            imported.added, imported.unchanged, imported.conflicts,
                        ));
                        self.entries = imported.entries;
                        self.page = 0;
                    }
                    Err(error) => self.feedback = Some(error),
                    Ok(None) => {}
                }
            }
            _ => {}
        }
    }

    fn write(&mut self, change: Change, visit: Arc<()>, ctx: &ComponentContext<TerminalApp>) {
        self.saving = true;
        self.feedback = None;
        let digest = self.digest;
        let source = self.source.clone();
        let finished = move |result| send(visit.clone(), Action::Updated(result));
        let rejected = finished(Err("The bookmark writer is unavailable".into()));
        ctx.spawn_background_with_rejection(
            move |_| {
                finished(
                    Store::user()
                        .and_then(|store| store.update(&digest, change, source.as_ref()))
                        .map_err(|error| format!("{error:#}")),
                )
            },
            rejected,
        );
    }

    fn import(&mut self, document: &Document, ctx: &ComponentContext<TerminalApp>) {
        let Some(owner) = crate::input::window() else {
            self.feedback = Some("The window is unavailable.".into());
            return;
        };
        let owner = owner.0 as usize;
        let first = document.snapshot.first + 1;
        let last = document.snapshot.first + document.snapshot.len();
        let digest = self.digest;
        let source = self.source.clone();
        let visit = document.visit.clone();
        let finished = move |result| send(visit.clone(), Action::Imported(result));
        let rejected = finished(Err("The bookmark import worker is unavailable".into()));
        self.saving = true;
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = (|| -> anyhow::Result<_> {
                    let folder = source
                        .as_ref()
                        .and_then(|source| source.path.parent())
                        .map(ToOwned::to_owned);
                    let Some(path) = file_picker::pick_paths_from_folder(
                        owner,
                        file_picker::Purpose::SshLogBookmarkFile { save: false },
                        folder,
                    )?
                    .into_iter()
                    .next() else {
                        return Ok(None);
                    };
                    let input = std::fs::File::open(path)?;
                    let imported =
                        Store::user()?.import(input, &digest, first..=last, source.as_ref())?;
                    Ok(Some(imported))
                })();
                finished(result.map_err(|error| format!("{error:#}")))
            },
            rejected,
        );
    }

    pub(super) fn view(
        &self,
        document: &Document,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let visit = document.visit.clone();
        Expander::new()
            .automation_name("Log bookmarks")
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.expanded)
            .on_is_expanded_changed(
                ctx.callback(move |expanded| send(visit.clone(), Action::Expand(expanded))),
            )
            .slots([
                SlotView::new(ExpanderSlot::Header, caption("Log bookmarks")),
                SlotView::new(
                    ExpanderSlot::Content,
                    StackPanel::new().spacing(4.0).children((
                        self.edit.as_ref().map_or_else(
                            || self.list(document, export_idle, ctx),
                            |edit| self.editor(edit, document, ctx),
                        ),
                        self.feedback.as_ref().map_or_else(View::empty, |feedback| {
                            caption(&diagnostics::safe_text(feedback)).into()
                        }),
                    )),
                ),
            ])
    }

    fn editor(&self, edit: &Edit, document: &Document, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = document.visit.clone();
        let label = edit.label.trim();
        StackPanel::new().spacing(4.0).children((
            caption(&format!("Bookmark line {}", edit.line)),
            TextBox::new()
                .automation_name("Bookmark name")
                .placeholder_text("Bookmark name")
                .is_enabled(!self.saving)
                .text(&edit.label)
                .on_text_changed(
                    ctx.callback(move |label| send(visit.clone(), Action::Name(label))),
                ),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(4.0)
                .children((
                    button(
                        "Save bookmark",
                        !self.saving
                            && !label.is_empty()
                            && label.chars().nth(LABEL_LIMIT).is_none(),
                        Action::Save,
                        document,
                        ctx,
                    ),
                    if self.entries.contains_key(&edit.line) {
                        button(
                            "Remove bookmark",
                            !self.saving,
                            Action::Remove,
                            document,
                            ctx,
                        )
                    } else {
                        View::empty()
                    },
                    button("Cancel", !self.saving, Action::Back, document, ctx),
                )),
        ))
    }

    fn list(&self, document: &Document, export_idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let add = current_line(document).map_or_else(View::empty, |line| {
            let label = if self.entries.contains_key(&line) {
                "Edit highlighted bookmark"
            } else {
                "Bookmark highlighted line"
            };
            button(label, true, Action::Edit(line), document, ctx)
        });
        let export = if self.entries.is_empty() {
            View::empty()
        } else {
            let visit = document.visit.clone();
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(export_idle && !self.saving)
                .on_click(ctx.callback(move |_| {
                    message(super::super::Action::Document(
                        visit.clone(),
                        super::Action::SaveBookmarks(BookmarkSaveKind::Excerpts),
                    ))
                }))
                .content("Save bookmarked excerpts…")
        };
        let files = View::component::<FileMenu>(FileMenuInput {
            visit: document.visit.clone(),
            enabled: export_idle && !self.saving && document.snapshot.len() != 0,
            can_export: !self.entries.is_empty(),
            sender: ctx.sender(),
        });
        let enabled = document.search.is_none() && document.page_request.is_none();
        let rows = self
            .entries
            .iter()
            .skip(self.page * PAGE_SIZE)
            .take(PAGE_SIZE)
            .map(|(&line, label)| {
                let visit = document.visit.clone();
                KeyedView::new(
                    format!("bookmark-{line}"),
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .automation_name(format!("Open bookmark line {line}"))
                        .is_enabled(enabled)
                        .on_click(ctx.callback(move |_| send(visit.clone(), Action::Open(line))))
                        .content(caption(&format!(
                            "{} · Line {line}",
                            diagnostics::safe_text(label)
                        ))),
                )
            });
        StackPanel::new().spacing(4.0).children((
            add,
            export,
            files,
            if self.entries.is_empty() {
                caption("No saved bookmarks").into()
            } else {
                StackPanel::new().keyed_children(rows)
            },
            if self.page_count() > 1 {
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(4.0)
                    .children((
                        button(
                            "Previous page",
                            self.page > 0,
                            Action::Page(false),
                            document,
                            ctx,
                        ),
                        button(
                            "Next page",
                            self.page + 1 < self.page_count(),
                            Action::Page(true),
                            document,
                            ctx,
                        ),
                    ))
            } else {
                View::empty()
            },
        ))
    }
}

#[derive(Clone)]
struct FileMenuInput {
    visit: Arc<()>,
    enabled: bool,
    can_export: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for FileMenuInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.enabled == other.enabled
            && self.can_export == other.can_export
    }
}

struct FileMenu;

impl Component for FileMenu {
    type Input = FileMenuInput;
    type Message = ();

    fn create(_: &FileMenuInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &FileMenuInput, _: &mut ViewContext<Self>) -> View {
        let visit = input.visit.clone();
        Button::new()
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Left)
            .automation_name("Bookmark files")
            .is_enabled(input.enabled)
            .content("Bookmark files")
            .menu(Menu::new(
                [
                    MenuItem::item("import", IMPORT),
                    if input.can_export {
                        MenuItem::item("export", EXPORT)
                    } else {
                        MenuItem::disabled("export", EXPORT)
                    },
                ],
                input
                    .sender
                    .callback(move |label: String| match label.as_str() {
                        IMPORT => send(visit.clone(), Action::Import),
                        EXPORT => message(super::super::Action::Document(
                            visit.clone(),
                            super::Action::SaveBookmarks(BookmarkSaveKind::File),
                        )),
                        _ => Message::ControlIdle,
                    }),
            ))
    }
}

fn button(
    label: &str,
    enabled: bool,
    action: Action,
    document: &Document,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let visit = document.visit.clone();
    Button::new()
        .style(ButtonStyle::Subtle)
        .horizontal_alignment(HorizontalAlignment::Left)
        .is_enabled(enabled)
        .on_click(ctx.callback(move |_| send(visit.clone(), action.clone())))
        .content(label)
}
