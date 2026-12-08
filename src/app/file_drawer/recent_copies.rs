use super::*;
use crate::app::text_diff::Difference;
use command_palette::query::Query;
use vscode::{
    Catalog, CopyEntry,
    recent::{self, Files, LocalComparison, LocalReview, LocalTarget, SavedFile},
};

mod deletion;
mod edit;
mod export;
mod live;
mod merge;
mod names;

pub(super) use live::Request as LiveRequest;

#[derive(Clone)]
pub enum Action {
    Show,
    Close(Arc<()>),
    Listed(Arc<()>, Result<Arc<Files>, String>),
    Filter(Arc<()>, String),
    Scope(Arc<()>, Scope),
    SelectFile(Arc<()>, String, Scope, Option<usize>),
    Open(Arc<()>, Hit),
    BrowseLocal(Arc<()>, Hit),
    BackFromLocal(Arc<()>),
    UseLocal(Arc<()>, PathBuf, LocalWork),
    CreateRollback(Arc<()>, PathBuf),
    RefreshReview(Arc<()>, PathBuf),
    SelectBaseline(Arc<()>, PathBuf, Option<PathBuf>),
    CompareLive(Arc<()>, PathBuf, bool),
    OpenMatchingDeployment(Arc<()>, Arc<live::Snapshot>),
    SaveLiveSnapshot(Arc<()>, Arc<live::Snapshot>),
    SaveComparison(Arc<()>, PathBuf),
    Edit(Arc<()>, edit::Action),
    Name(Arc<()>, names::Action),
    ShowVersionActions(Arc<()>, PathBuf, bool),
    SetArchived(Arc<()>, PathBuf, bool),
    DeleteVersion(Arc<()>, deletion::Action),
    Merge(Arc<()>, merge::Action),
    LocalReady(Arc<()>, Result<LocalUpdate, String>),
    ReviewOnSsh(Arc<()>, Arc<LocalReview>),
    SshReviewReady(Arc<()>, String, Result<vscode::Update, String>),
    Restore(Arc<()>, Arc<LocalReview>),
}

#[derive(Clone, Copy)]
pub enum LocalWork {
    Review,
    Open,
    Save,
    Import,
}

#[derive(Clone)]
pub enum LocalUpdate {
    Listed(Arc<Catalog>),
    Reviewed(Arc<LocalReview>),
    DirectReview {
        catalog: Arc<Catalog>,
        path: PathBuf,
        review: Result<Arc<LocalReview>, String>,
    },
    Compared(Arc<LocalComparison>),
    LiveCompared(Arc<live::Snapshot>),
    Refreshed {
        entry: Arc<CopyEntry>,
        review: Arc<LocalReview>,
        comparison: Option<Arc<LocalComparison>>,
    },
    Merge(merge::Update),
    Editing(Arc<recent::EditSource>),
    Named(Arc<CopyEntry>),
    ArchiveChanged(Arc<CopyEntry>),
    Deleted(PathBuf),
    NewVersion {
        entry: Arc<CopyEntry>,
        catalog: Arc<Catalog>,
        review: Arc<LocalReview>,
        saved: &'static str,
    },
    Opened,
    Saved(PathBuf),
    ComparisonSaved(PathBuf),
    Cancelled,
}

struct LocalCopies {
    ticket: Arc<()>,
    remote: String,
    origin: Option<Arc<str>>,
    target: Arc<LocalTarget>,
    catalog: Option<Arc<Catalog>>,
    selected: Option<LocalSelection>,
}

struct LocalSelection {
    path: PathBuf,
    label: String,
    name: Option<String>,
    archived: bool,
    deployed: bool,
    show_actions: bool,
    review: Option<Arc<LocalReview>>,
    comparison: Option<Comparison>,
    merge: Option<merge::State>,
    edit: Option<edit::State>,
    naming: Option<names::State>,
    delete_confirmation: Option<Arc<()>>,
}

struct SavedComparison {
    baseline: PathBuf,
    snapshot: Option<Arc<LocalComparison>>,
}

enum Comparison {
    Saved(SavedComparison),
    Live(Option<Arc<live::Snapshot>>),
}

#[derive(PartialEq, Eq)]
enum Baseline {
    Original,
    Saved(PathBuf),
    Live,
}

impl LocalSelection {
    fn from_entry(entry: &CopyEntry) -> Self {
        Self {
            path: entry.path.clone(),
            label: entry.label.clone(),
            name: entry.name.clone(),
            archived: entry.archived,
            deployed: entry.deployed_at.is_some(),
            show_actions: false,
            review: None,
            comparison: None,
            merge: None,
            edit: None,
            naming: None,
            delete_confirmation: None,
        }
    }

    fn is_editing(&self) -> bool {
        self.edit.is_some() || self.naming.is_some()
    }

    fn saved_comparison(&self) -> Option<&SavedComparison> {
        match &self.comparison {
            Some(Comparison::Saved(comparison)) => Some(comparison),
            _ => None,
        }
    }

    fn diff_baseline(&self) -> Baseline {
        match &self.comparison {
            Some(Comparison::Saved(comparison)) => Baseline::Saved(comparison.baseline.clone()),
            Some(Comparison::Live(_)) => Baseline::Live,
            None => Baseline::Original,
        }
    }

    fn restore_review(&self) -> Option<&Arc<LocalReview>> {
        if self.archived
            || self.merge.is_some()
            || self.is_editing()
            || matches!(
                self.comparison,
                Some(
                    Comparison::Live(_) | Comparison::Saved(SavedComparison { snapshot: None, .. })
                )
            )
        {
            return None;
        }
        self.review.as_ref()
    }

    fn rollback_source(&self) -> Option<&Arc<LocalReview>> {
        self.restore_review()
            .filter(|review| self.comparison.is_none() && review.can_create_rollback())
    }
}

pub(in crate::app) struct Panel {
    offline: bool,
    ticket: Arc<()>,
    revision: u64,
    files: Option<Result<Arc<Files>, String>>,
    query: String,
    scope: Scope,
    hits: SearchHits,
    selected_file: Option<usize>,
    opening: bool,
    status: String,
    local: Option<LocalCopies>,
}

const MAX_VISIBLE_FILES: usize = 64;
const UNKNOWN_ORIGIN: &str = "Unknown SSH destination";
const ORIGINAL_BASELINE: &str = "Original SSH file";
const ROLLBACK_BASELINE: &str = "Version to roll back";
const LIVE_BASELINE: &str = "Current SSH file";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Files,
    Named,
    Deployed,
    Archived,
}

impl Scope {
    const ALL: [Self; 4] = [Self::Files, Self::Named, Self::Deployed, Self::Archived];

    fn label(self) -> &'static str {
        match self {
            Self::Files => "Saved files",
            Self::Named => "Named versions",
            Self::Deployed => "Deployed versions",
            Self::Archived => "Archived versions",
        }
    }

    fn list_name(self) -> &'static str {
        match self {
            Self::Files => "Saved file paths",
            Self::Named => "Named version results",
            Self::Deployed => "Deployed version results",
            Self::Archived => "Archived version results",
        }
    }
}

#[derive(Default)]
struct SearchHits {
    indices: Vec<Hit>,
    total: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Hit {
    file: usize,
    version: Option<usize>,
}

impl Hit {
    fn file(file: usize) -> Self {
        Self {
            file,
            version: None,
        }
    }
}

fn search_paths(files: &Files, query: &str) -> SearchHits {
    let pattern = Query::names_and_details(query);
    let mut ranked: Vec<_> = files
        .paths
        .iter()
        .enumerate()
        .filter(|(_, file)| file.has_active_copy())
        .filter_map(|(index, file)| {
            if pattern.is_empty() {
                return Some((Default::default(), index));
            }
            let path = &file.path;
            let name = path.rsplit('/').next().unwrap_or(path);
            let details = file.origin.as_ref().map_or_else(
                || path.to_lowercase(),
                |origin| format!("{path}\n{origin}").to_lowercase(),
            );
            let rank = pattern.rank(name, &name.to_lowercase(), &details)?;
            Some((rank, index))
        })
        .collect();
    ranked.sort_unstable();
    SearchHits {
        total: ranked.len(),
        indices: ranked
            .into_iter()
            .take(MAX_VISIBLE_FILES)
            .map(|(_, index)| Hit::file(index))
            .collect(),
    }
}

fn search_versions(files: &Files, query: &str, scope: Scope) -> SearchHits {
    let pattern = Query::names_and_details(query);
    let mut ranked = Vec::new();
    for (file_index, file) in files.paths.iter().enumerate() {
        let path = file.path.as_str();
        let basename = path.rsplit('/').next().unwrap_or(path);
        let origin = file.origin.as_deref().unwrap_or_default();
        for (version, copy) in file.copies.iter().enumerate() {
            let shown = match scope {
                Scope::Named => !copy.archived && copy.name.is_some(),
                Scope::Deployed => !copy.archived && copy.deployed_at.is_some(),
                Scope::Archived => copy.archived,
                Scope::Files => false,
            };
            if !shown {
                continue;
            }
            let name = copy.name.as_deref().unwrap_or_default();
            let fields = [
                (name, true),
                (basename, true),
                (path, false),
                (origin, false),
            ];
            if let Some(rank) = pattern.rank_text_fields(fields.into_iter()) {
                ranked.push((
                    rank,
                    std::cmp::Reverse(copy.deployed_at.or(copy.modified)),
                    Hit {
                        file: file_index,
                        version: Some(version),
                    },
                ));
            }
        }
    }
    ranked.sort_unstable();
    SearchHits {
        total: ranked.len(),
        indices: ranked
            .into_iter()
            .take(MAX_VISIBLE_FILES)
            .map(|(_, _, hit)| hit)
            .collect(),
    }
}

pub(super) struct Open {
    ticket: Arc<()>,
    generation: u64,
    path: String,
    review: Option<Arc<LocalReview>>,
}

impl Panel {
    fn new(offline: bool) -> Self {
        Self {
            offline,
            ticket: Arc::new(()),
            revision: 0,
            files: None,
            query: String::new(),
            scope: Scope::Files,
            hits: SearchHits::default(),
            selected_file: None,
            opening: false,
            status: String::new(),
            local: None,
        }
    }

    pub(in crate::app) fn dialog_key(&self, base: &str) -> String {
        if self.revision == 0 {
            base.to_owned()
        } else {
            format!("{base}-{}", self.revision)
        }
    }

    pub(in crate::app) fn dialog(
        &self,
        message: impl Fn(Action) -> Message + Copy + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let mut rows = Vec::new();
        if let Some(local) = &self.local {
            rows = local.rows(self.opening, self.offline, message, context);
        } else {
            self.file_rows(&mut rows, message, context);
        }
        let mut content = Vec::new();
        if self.local.is_none() {
            let ticket = self.ticket.clone();
            let filter = match self.scope {
                Scope::Named => "Filter named versions",
                Scope::Deployed => "Filter deployed versions",
                Scope::Archived => "Filter archived versions",
                Scope::Files if self.offline => "Filter by saved path or SSH destination",
                Scope::Files => "Filter saved file paths",
            };
            content.push(KeyedView::new(
                "filter",
                TextBox::new()
                    .automation_name(filter)
                    .placeholder_text(if self.scope != Scope::Files {
                        "Search by version name, path or SSH destination"
                    } else {
                        filter
                    })
                    .is_enabled(!self.opening)
                    .on_text_changed(
                        context
                            .callback(move |query| message(Action::Filter(ticket.clone(), query))),
                    )
                    .text(&self.query),
            ));
        }
        if !self.status.is_empty() {
            content.push(KeyedView::new(
                "status",
                TextBlock::new()
                    .automation_id("sftp-saved-copy-status")
                    .text(&self.status)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        let paths = StackPanel::new().spacing(6.0).keyed_children(rows);
        content.push(KeyedView::new(
            "paths",
            if self.local.is_some() {
                ScrollViewer::new().max_height(330.0).content(paths)
            } else {
                paths
            },
        ));
        let ticket = self.ticket.clone();
        ContentDialog::new()
            .title(if self.offline {
                "Offline SFTP working copies"
            } else {
                "Files with saved VS Code copies"
            })
            .close_button_text("Close saved copies")
            .is_open(true)
            .on_closed(context.callback(move |_| message(Action::Close(ticket.clone()))))
            .content(
                StackPanel::new()
                    .min_width(300.0)
                    .spacing(6.0)
                    .keyed_children(content),
            )
    }

    fn file_rows(
        &self,
        rows: &mut Vec<KeyedView>,
        message: impl Fn(Action) -> Message + Copy + 'static,
        context: &ViewContext<TerminalApp>,
    ) {
        match &self.files {
            None => rows.push(KeyedView::new(
                "loading",
                TextBlock::new().text("Finding saved copies…"),
            )),
            Some(Err(error)) => rows.push(KeyedView::new(
                "error",
                TextBlock::new()
                    .text(error)
                    .text_wrapping(TextWrapping::Wrap),
            )),
            Some(Ok(files)) => {
                if files.paths.is_empty() {
                    rows.push(KeyedView::new(
                        "empty",
                        TextBlock::new().text(if self.offline {
                            "No indexed SFTP working copies on this PC."
                        } else {
                            "No saved copies for this SSH connection."
                        }),
                    ));
                } else if self.hits.total == 0 {
                    rows.push(KeyedView::new(
                        "no-matches",
                        TextBlock::new().text(match self.scope {
                            Scope::Named => "No matching named versions.",
                            Scope::Deployed => "No matching deployed versions.",
                            Scope::Archived => "No matching archived versions.",
                            Scope::Files => "No matching saved files.",
                        }),
                    ));
                }
                if !self.hits.indices.is_empty() {
                    let ticket = self.ticket.clone();
                    let query = self.query.clone();
                    let scope = self.scope;
                    rows.push(KeyedView::new(
                        format!("file-list-{}-{}", scope.label(), self.query),
                        ListView::new()
                            .automation_name(scope.list_name())
                            .selection_mode(ListViewSelectionMode::Single)
                            .max_height(250.0)
                            .selected_index(self.selected_file)
                            .on_selection_changed(context.callback(move |index| {
                                message(Action::SelectFile(
                                    ticket.clone(),
                                    query.clone(),
                                    scope,
                                    index,
                                ))
                            }))
                            .collection_slot(
                                ListViewSlot::Items,
                                self.hits.indices.iter().map(|&hit| {
                                    let file = &files.paths[hit.file];
                                    let version = hit.version.map(|index| &file.copies[index]);
                                    let title =
                                        version.and_then(|copy| copy.name.as_deref()).map_or_else(
                                            || file.path.clone(),
                                            |name| format!("{name} · {}", file.path),
                                        );
                                    let label = self
                                        .offline
                                        .then(|| file.origin.as_deref().unwrap_or(UNKNOWN_ORIGIN));
                                    let details =
                                        StackPanel::new().spacing(2.0).children((
                                            TextBlock::new()
                                                .text(version.map_or(file.path.as_str(), |copy| {
                                                    copy.label.as_str()
                                                }))
                                                .text_wrapping(TextWrapping::Wrap),
                                            version.map_or_else(View::empty, |_| {
                                                TextBlock::new()
                                                    .font_size(12.0)
                                                    .text(&file.path)
                                                    .text_wrapping(TextWrapping::Wrap)
                                                    .into()
                                            }),
                                            label.map_or_else(View::empty, |origin| {
                                                TextBlock::new()
                                                    .font_size(12.0)
                                                    .text(origin)
                                                    .text_wrapping(TextWrapping::Wrap)
                                                    .into()
                                            }),
                                            if version.is_none() {
                                                file.modified.map_or_else(View::empty, |time| {
                                                    TextBlock::new().font_size(12.0).text(
                                                    chrono::DateTime::<chrono::Local>::from(time)
                                                        .format("%Y-%m-%d %H:%M %:z").to_string(),
                                                ).into()
                                                })
                                            } else {
                                                View::empty()
                                            },
                                        ));
                                    KeyedView::new(
                                        version.map_or_else(
                                            || file.target.digest.clone(),
                                            |copy| copy.path.to_string_lossy().into_owned(),
                                        ),
                                        ListViewItem::new()
                                            .automation_name(label.map_or_else(
                                                || title.clone(),
                                                |origin| format!("{title} · {origin}"),
                                            ))
                                            .content(details),
                                    )
                                }),
                            ),
                    ));
                    let button = |label: &str, action: fn(Arc<()>, Hit) -> Action| {
                        let action = self
                            .selected_index()
                            .map(|index| action(self.ticket.clone(), index));
                        Button::new()
                            .is_enabled(action.is_some() && !self.opening)
                            .on_click(context.callback(move |_| {
                                action.clone().map_or(Message::ControlIdle, message)
                            }))
                            .content(label)
                    };
                    rows.push(KeyedView::new(
                        "file-actions",
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(6.0)
                            .children((
                                button(
                                    if scope != Scope::Files {
                                        "Review version…"
                                    } else {
                                        "Local copies…"
                                    },
                                    Action::BrowseLocal,
                                ),
                                if self.offline || scope != Scope::Files {
                                    View::empty()
                                } else {
                                    button("Open remote file…", Action::Open)
                                },
                            )),
                    ));
                }
                if self.hits.total > self.hits.indices.len() {
                    rows.push(KeyedView::new(
                        "visible-count",
                        TextBlock::new()
                            .text(format!(
                                "Showing {} of {} {}. Refine the filter to see more.",
                                self.hits.indices.len(),
                                self.hits.total,
                                if self.scope != Scope::Files {
                                    "versions"
                                } else {
                                    "paths"
                                }
                            ))
                            .text_wrapping(TextWrapping::Wrap),
                    ));
                }
                if files.scan_limited {
                    rows.push(KeyedView::new(
                        "limit",
                        TextBlock::new()
                            .text(if self.offline {
                                "The saved-copy scan reached its limit. Some copies may be missing."
                            } else {
                                "The saved-copy scan reached its limit. For additional copies, use Recover VS Code copy from the file editor."
                            })
                            .text_wrapping(TextWrapping::Wrap),
                    ));
                }
                let ticket = self.ticket.clone();
                rows.push(KeyedView::new(
                    "saved-copy-view",
                    ComboBox::new()
                        .automation_name("Saved copy view")
                        .items_source(Scope::ALL.map(Scope::label))
                        .selected_index(Scope::ALL.iter().position(|scope| *scope == self.scope))
                        .is_enabled(!self.opening)
                        .on_selection_changed(context.callback(move |index: Option<usize>| {
                            index
                                .and_then(|index| Scope::ALL.get(index))
                                .map_or(Message::ControlIdle, |scope| {
                                    message(Action::Scope(ticket.clone(), *scope))
                                })
                        })),
                ));
            }
        }
    }

    fn selected_index(&self) -> Option<Hit> {
        self.hits.indices.get(self.selected_file?).copied()
    }

    fn reviewed_copy(&self, ticket: &Arc<()>, review: &Arc<LocalReview>) -> Option<&LocalCopies> {
        let local = self.local.as_ref()?;
        (!self.opening
            && Arc::ptr_eq(&local.ticket, ticket)
            && local
                .selected
                .as_ref()
                .and_then(LocalSelection::restore_review)
                .is_some_and(|selected| Arc::ptr_eq(selected, review)))
        .then_some(local)
    }

    fn set_hits(&mut self, hits: SearchHits) {
        self.selected_file = (!hits.indices.is_empty()).then_some(0);
        self.hits = hits;
    }

    fn refresh_hits(&mut self) {
        let hits = self
            .files
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .map_or_else(SearchHits::default, |files| match self.scope {
                Scope::Files => search_paths(files, &self.query),
                scope => search_versions(files, &self.query, scope),
            });
        self.set_hits(hits);
    }

    fn update_index(&mut self, digest: &str, entry: &CopyEntry) {
        if let Some(Ok(files)) = &mut self.files {
            Arc::make_mut(files).update_version(digest, entry);
        }
        self.refresh_hits();
    }

    fn selected_result(
        &self,
        ticket: &Arc<()>,
        index: Hit,
    ) -> Option<(&SavedFile, Option<&CopyEntry>)> {
        if !Arc::ptr_eq(&self.ticket, ticket)
            || self.opening
            || self.local.is_some()
            || self.selected_index() != Some(index)
        {
            return None;
        }
        let file = self.files.as_ref()?.as_ref().ok()?.paths.get(index.file)?;
        let version = match index.version {
            Some(version) => Some(file.copies.get(version)?),
            None => None,
        };
        Some((file, version))
    }
}

impl LocalCopies {
    fn update_catalog_entry(&mut self, entry: &CopyEntry) {
        if let Some(catalog) = &mut self.catalog
            && let Some(current) = Arc::make_mut(catalog)
                .copies
                .iter_mut()
                .find(|copy| copy.path == entry.path)
        {
            current.clone_from(entry);
        }
    }

    fn rows(
        &self,
        opening: bool,
        offline: bool,
        message: impl Fn(Action) -> Message + Copy + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let ticket = self.ticket.clone();
        let back = if self.selected.is_some() {
            "Back to local copies"
        } else {
            "Back to saved files"
        };
        let mut rows = Vec::new();
        if self
            .selected
            .as_ref()
            .is_none_or(|selected| !selected.is_editing())
        {
            rows.push(KeyedView::new(
                "back",
                Button::new()
                    .is_enabled(!opening)
                    .on_click(
                        context.callback(move |_| message(Action::BackFromLocal(ticket.clone()))),
                    )
                    .content(back),
            ));
        }
        rows.push(KeyedView::new(
            "remote-path",
            TextBlock::new()
                .text(&self.remote)
                .text_wrapping(TextWrapping::Wrap),
        ));
        if offline {
            rows.push(KeyedView::new(
                "ssh-destination",
                TextBlock::new()
                    .text(self.origin.as_deref().unwrap_or(UNKNOWN_ORIGIN))
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        if let Some(selected) = &self.selected {
            if let Some(confirmation) = &selected.delete_confirmation {
                rows.extend(deletion::rows(
                    &self.ticket,
                    selected,
                    confirmation,
                    message,
                    context,
                ));
                return rows;
            }
            if let Some(naming) = &selected.naming {
                rows.extend(naming.rows(
                    &self.ticket,
                    selected.name.as_deref(),
                    opening,
                    message,
                    context,
                ));
                return rows;
            }
            if let Some(edit) = &selected.edit {
                rows.extend(edit.rows(&self.ticket, opening, message, context));
                return rows;
            }
            if let Some(merge) = &selected.merge {
                rows.extend(merge.rows(&self.ticket, opening, message, context));
                return rows;
            }
            let open =
                Action::UseLocal(self.ticket.clone(), selected.path.clone(), LocalWork::Open);
            let save =
                Action::UseLocal(self.ticket.clone(), selected.path.clone(), LocalWork::Save);
            let edit_ticket = self.ticket.clone();
            let actions_ticket = self.ticket.clone();
            let actions_path = selected.path.clone();
            let mut version_actions = vec![
                (
                    "name-version",
                    "Name version…",
                    Action::Name(
                        self.ticket.clone(),
                        names::Action::Show(selected.path.clone()),
                    ),
                ),
                (
                    "archive-version",
                    if selected.archived {
                        "Return to active copies"
                    } else {
                        "Archive version"
                    },
                    Action::SetArchived(
                        self.ticket.clone(),
                        selected.path.clone(),
                        !selected.archived,
                    ),
                ),
            ];
            if selected.archived {
                version_actions.push((
                    "delete-version",
                    "Delete archived version…",
                    Action::DeleteVersion(
                        self.ticket.clone(),
                        deletion::Action::Review(selected.path.clone()),
                    ),
                ));
            } else {
                version_actions.insert(
                    0,
                    (
                        "import-version",
                        "Import local version…",
                        Action::UseLocal(
                            self.ticket.clone(),
                            selected.path.clone(),
                            LocalWork::Import,
                        ),
                    ),
                );
            }
            rows.push(KeyedView::new(
                "version",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        TextBlock::new()
                            .vertical_alignment(VerticalAlignment::Center)
                            .text_wrapping(TextWrapping::Wrap)
                            .text(&selected.label),
                        if selected.archived {
                            View::empty()
                        } else {
                            Button::new()
                                .grid_column(1)
                                .is_enabled(!opening && selected.review.is_some())
                                .on_click(context.callback(move |_| {
                                    message(Action::Edit(edit_ticket.clone(), edit::Action::Start))
                                }))
                                .content("Edit copy…")
                        },
                        ToggleButton::new()
                            .grid_column(2)
                            .automation_name("Version actions")
                            .is_checked(selected.show_actions)
                            .is_enabled(!opening)
                            .on_is_checked_changed(context.callback(move |show| {
                                message(Action::ShowVersionActions(
                                    actions_ticket.clone(),
                                    actions_path.clone(),
                                    show,
                                ))
                            }))
                            .content("Version actions"),
                    )),
            ));
            rows.push(KeyedView::new(
                "local-options",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        Button::new()
                            .automation_name(format!(
                                "Open local copy {} in VS Code",
                                selected.path.display()
                            ))
                            .is_enabled(!opening && !selected.deployed)
                            .on_click(context.callback(move |_| message(open.clone())))
                            .content("Open in VS Code"),
                        Button::new()
                            .automation_name(format!(
                                "Save local copy {} as",
                                selected.path.display()
                            ))
                            .is_enabled(!opening)
                            .on_click(context.callback(move |_| message(save.clone())))
                            .content("Save as…"),
                    )),
            ));
            if selected.show_actions {
                rows.push(KeyedView::new(
                    "version-actions",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .keyed_children(version_actions.into_iter().map(|(key, label, action)| {
                            KeyedView::new(
                                key,
                                Button::new()
                                    .is_enabled(!opening)
                                    .on_click(context.callback(move |_| message(action.clone())))
                                    .content(label),
                            )
                        })),
                ));
                if !selected.archived {
                    let rollback =
                        Action::CreateRollback(self.ticket.clone(), selected.path.clone());
                    rows.push(KeyedView::new(
                        "create-rollback",
                        Button::new()
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .is_enabled(!opening && selected.rollback_source().is_some())
                            .on_click(context.callback(move |_| message(rollback.clone())))
                            .content("Create rollback version"),
                    ));
                }
            }
            if let Some(review) = selected.restore_review().filter(|_| !offline) {
                let button = |label: &str, action: Action| {
                    Button::new()
                        .is_enabled(!opening)
                        .on_click(context.callback(move |_| message(action.clone())))
                        .content(label)
                };
                rows.push(KeyedView::new(
                    "ssh-copy-actions",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .children((
                            button(
                                "Review on SSH…",
                                Action::ReviewOnSsh(self.ticket.clone(), review.clone()),
                            ),
                            button(
                                "Restore to SSH…",
                                Action::Restore(self.ticket.clone(), review.clone()),
                            ),
                        )),
                ));
            }
            let baseline = selected
                .review
                .as_ref()
                .and_then(|review| {
                    self.baseline_picker(
                        selected,
                        if review.uses_rollback_baseline() {
                            ROLLBACK_BASELINE
                        } else {
                            ORIGINAL_BASELINE
                        },
                        offline,
                        opening,
                        message,
                        context,
                    )
                })
                .unwrap_or_else(|| {
                    if let Some(review) = &selected.review {
                        TextBlock::new()
                            .text(if review.uses_rollback_baseline() {
                                "Changes from the version to roll back"
                            } else {
                                "Changes from the original SSH file"
                            })
                            .into()
                    } else {
                        View::empty()
                    }
                });
            let live = matches!(selected.comparison, Some(Comparison::Live(_)));
            let refresh = if live {
                Action::CompareLive(self.ticket.clone(), selected.path.clone(), true)
            } else {
                Action::RefreshReview(self.ticket.clone(), selected.path.clone())
            };
            rows.push(KeyedView::new(
                "review-controls",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        baseline,
                        Button::new()
                            .grid_column(1)
                            .vertical_alignment(VerticalAlignment::Bottom)
                            .is_enabled(!opening)
                            .on_click(context.callback(move |_| message(refresh.clone())))
                            .content(if live {
                                "Refresh SSH comparison"
                            } else {
                                "Refresh review"
                            }),
                    )),
            ));
            if let Some(review) = &selected.review {
                if selected
                    .saved_comparison()
                    .is_some_and(|choice| choice.snapshot.is_some())
                {
                    let ticket = self.ticket.clone();
                    rows.push(KeyedView::new(
                        "merge-copies",
                        Button::new()
                            .is_enabled(!opening)
                            .on_click(context.callback(move |_| {
                                message(Action::Merge(ticket.clone(), merge::Action::Start))
                            }))
                            .content("Merge these copies…"),
                    ));
                }
                let (difference, identical, name) = match &selected.comparison {
                    Some(Comparison::Saved(comparison)) => (
                        comparison
                            .snapshot
                            .as_ref()
                            .map(|pair| Ok(&pair.difference)),
                        "The two saved copies are identical.",
                        "Local working-copy differences",
                    ),
                    Some(Comparison::Live(snapshot)) => (
                        snapshot.as_ref().map(|snapshot| Ok(&snapshot.difference)),
                        "The current SSH file matches this saved version.",
                        "Changes from saved version to current SSH file",
                    ),
                    None => (
                        Some(review.difference.as_ref()),
                        "This copy matches its saved original.",
                        "Local working-copy differences",
                    ),
                };
                if let Some(difference) = difference {
                    if let Some(Comparison::Live(Some(snapshot))) = &selected.comparison {
                        snapshot.append_match(
                            &mut rows,
                            &self.ticket,
                            &selected.path,
                            opening,
                            message,
                            context,
                        );
                    }
                    if difference.is_ok() {
                        let save =
                            Action::SaveComparison(self.ticket.clone(), selected.path.clone());
                        let save_snapshot = match &selected.comparison {
                            Some(Comparison::Live(Some(snapshot))) => {
                                let save =
                                    Action::SaveLiveSnapshot(self.ticket.clone(), snapshot.clone());
                                Button::new()
                                    .is_enabled(!opening)
                                    .on_click(context.callback(move |_| message(save.clone())))
                                    .content("Save SSH snapshot")
                            }
                            _ => View::empty(),
                        };
                        rows.push(KeyedView::new(
                            "save-comparison",
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(6.0)
                                .children((
                                    Button::new()
                                        .is_enabled(!opening)
                                        .on_click(context.callback(move |_| message(save.clone())))
                                        .content("Save comparison as text…"),
                                    save_snapshot,
                                )),
                        ));
                    }
                    if live && difference.is_ok_and(|diff| !diff.changes.is_empty()) {
                        rows.push(KeyedView::new(
                            "ssh-difference-label",
                            TextBlock::new()
                                .text("Changes from the saved version to the current SSH file"),
                        ));
                    }
                    rows.push(KeyedView::new(
                        "difference",
                        match difference {
                            Ok(difference) if difference.changes.is_empty() => {
                                TextBlock::new().text(identical).into()
                            }
                            Ok(difference) => {
                                vscode::difference_view(difference, name, TextWrapping::Wrap)
                            }
                            Err(error) => TextBlock::new()
                                .text(error)
                                .text_wrapping(TextWrapping::Wrap)
                                .into(),
                        },
                    ));
                }
            }
            return rows;
        }
        if let Some(catalog) = &self.catalog {
            if catalog.copies.is_empty() {
                rows.push(KeyedView::new(
                    "empty",
                    TextBlock::new().text("No registered local copies are available."),
                ));
            }
            for copy in &catalog.copies {
                let review =
                    Action::UseLocal(self.ticket.clone(), copy.path.clone(), LocalWork::Review);
                let name = format!("Review local copy {}", copy.path.display());
                rows.push(KeyedView::new(
                    name.as_str(),
                    Button::new()
                        .automation_name(&name)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .is_enabled(!opening)
                        .on_click(context.callback(move |_| message(review.clone())))
                        .content(
                            TextBlock::new()
                                .text(&copy.label)
                                .text_wrapping(TextWrapping::Wrap),
                        ),
                ));
            }
            if catalog.limited {
                rows.push(KeyedView::new(
                    "limit",
                    TextBlock::new().text("Additional local copies are omitted."),
                ));
            }
        }
        rows
    }

    fn baseline_picker(
        &self,
        selected: &LocalSelection,
        baseline_label: &str,
        offline: bool,
        opening: bool,
        message: impl Fn(Action) -> Message + Copy + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let catalog = self.catalog.as_ref()?;
        let mut choices = vec![Baseline::Original];
        let mut labels = vec![baseline_label];
        if !offline {
            choices.push(Baseline::Live);
            labels.push(LIVE_BASELINE);
        }
        if !selected.archived {
            for copy in catalog
                .copies
                .iter()
                .filter(|copy| copy.path != selected.path)
            {
                choices.push(Baseline::Saved(copy.path.clone()));
                labels.push(&copy.label);
            }
        }
        if choices.len() < 2 {
            return None;
        }
        let baseline = selected.diff_baseline();
        let index = choices.iter().position(|choice| choice == &baseline);
        let ticket = self.ticket.clone();
        let selected = selected.path.clone();
        // WinUI resets selection when its items source is replaced.
        let items_key = labels.join("\n");
        Some(
            StackPanel::new().spacing(4.0).keyed_children([
                KeyedView::new("compare-label", TextBlock::new().text("Compare against")),
                KeyedView::new(
                    items_key,
                    ComboBox::new()
                        .automation_name("Compare against")
                        .items_source(labels)
                        .selected_index(index)
                        .is_enabled(!opening)
                        .on_selection_changed(context.callback(move |index: Option<usize>| {
                            index.and_then(|index| choices.get(index)).map_or(
                                Message::ControlIdle,
                                |baseline| match baseline {
                                    Baseline::Original => message(Action::SelectBaseline(
                                        ticket.clone(),
                                        selected.clone(),
                                        None,
                                    )),
                                    Baseline::Saved(path) => message(Action::SelectBaseline(
                                        ticket.clone(),
                                        selected.clone(),
                                        Some(path.clone()),
                                    )),
                                    Baseline::Live => message(Action::CompareLive(
                                        ticket.clone(),
                                        selected.clone(),
                                        false,
                                    )),
                                },
                            )
                        })),
                ),
            ]),
        )
    }
}

impl FileDrawer {
    pub(super) fn can_show_recent_copies(&self) -> bool {
        self.editor.is_none() && self.can_reveal_path()
    }

    pub(super) fn can_browse_recent_copies(&self) -> bool {
        self.open && self.generation != 0 && self.can_show_recent_copies()
    }

    pub(super) fn recent_copies_action(
        &mut self,
        pane: u64,
        action: Action,
        session: &Session,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        let message = connected(pane, self.generation);
        match action {
            Action::Show if self.can_browse_recent_copies() => {
                let connection = session
                    .ssh_connection_at(self.generation)
                    .context("The SSH connection changed")?;
                let peer = BookmarkPeer::from_connection(&connection);
                self.end_filter_edit();
                show_panel(
                    &mut self.recent_copies,
                    false,
                    message,
                    context,
                    move |data| recent::list(data, &peer),
                );
            }
            Action::Show => {}
            Action::CompareLive(ticket, copy, refresh) => {
                self.compare_recent_live(pane, session, ticket, copy, refresh, context);
            }
            Action::Restore(ticket, review) => {
                let Some(panel) = &mut self.recent_copies else {
                    return Ok(());
                };
                let Some(local) = panel.reviewed_copy(&ticket, &review) else {
                    return Ok(());
                };
                if self.pending.is_some()
                    || self.parsing
                    || self.editor.is_some()
                    || session.ssh_connection_at(self.generation).is_none()
                {
                    panel.status =
                        "The SSH editor is unavailable. Reopen the file list to try again.".into();
                    return Ok(());
                }
                let (parent, _) = recent::split_remote_file(&local.remote)
                    .context("The saved remote path is unavailable")?;
                let parent = parent.to_owned();
                self.recent_copies = None;
                self.show_entry_dialog(self.directory.clone(), EditAction::RestoreCopy(review));
                self.dialog.as_mut().unwrap().name = parent;
            }
            Action::ReviewOnSsh(ticket, review) => {
                let Some(path) = self
                    .recent_copies
                    .as_ref()
                    .and_then(|panel| panel.reviewed_copy(&ticket, &review))
                    .map(|local| local.remote.clone())
                else {
                    return Ok(());
                };
                self.open_recent_copy(pane, session, path, Some(review), context);
            }
            Action::Open(ticket, index) => {
                let Some(path) = self
                    .recent_copies
                    .as_ref()
                    .and_then(|panel| panel.selected_result(&ticket, index))
                    .and_then(|(file, version)| version.is_none().then(|| file.path.clone()))
                else {
                    return Ok(());
                };
                self.open_recent_copy(pane, session, path, None, context);
            }
            action => update_panel(&mut self.recent_copies, action, message, context),
        }
        Ok(())
    }

    fn open_recent_copy(
        &mut self,
        pane: u64,
        session: &Session,
        path: String,
        review: Option<Arc<LocalReview>>,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(panel) = &mut self.recent_copies else {
            return;
        };
        if self.pending.is_some()
            || self.parsing
            || self.editor.is_some()
            || session.ssh_connection_at(self.generation).is_none()
        {
            panel.status =
                "The SSH editor is unavailable. Reopen the file list to try again.".into();
            return;
        }
        panel.opening = true;
        panel.status = "Reading the current remote file…".into();
        let request = Open {
            ticket: panel.ticket.clone(),
            path: path.clone(),
            generation: self.generation,
            review,
        };
        if let Err(error) = self.job(
            pane,
            session,
            Operation::PreviewText { path },
            Step::OpenRecentCopy(request),
            context,
        ) && let Some(panel) = &mut self.recent_copies
        {
            panel.opening = false;
            panel.status = format!("{error:#}");
        }
    }

    pub(super) fn finish_recent_copy(
        &mut self,
        pane: u64,
        session: &Session,
        request: Open,
        result: Result<Value, String>,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(panel) = self.recent_copies.as_mut().filter(|panel| {
            self.generation == request.generation && Arc::ptr_eq(&panel.ticket, &request.ticket)
        }) else {
            return;
        };
        if let (Ok(reply), Some((parent, name))) =
            (&result, recent::split_remote_file(&request.path))
            && let Some(text) = reply["text"].as_str()
            && let Some(connection) = session.ssh_connection_at(self.generation)
            && self.editor.is_none()
        {
            if let Some(review) = request.review {
                panel.status = "Comparing with the current remote file…".into();
                let current = text.to_owned();
                let message = connected(pane, request.generation);
                let send = move |result| {
                    message(Action::SshReviewReady(
                        request.ticket.clone(),
                        request.path.clone(),
                        result,
                    ))
                };
                let rejected = send(Err("The working-copy reviewer is unavailable".into()));
                context.spawn_background_with_rejection(
                    move |_| {
                        send(
                            review
                                .review_on_ssh(current)
                                .map_err(|error| format!("{error:#}")),
                        )
                    },
                    rejected,
                );
                return;
            }
            self.recent_copies = None;
            self.open_editor(
                parent.into(),
                name.into(),
                Some(text.into()),
                Some(BookmarkPeer::from_connection(&connection)),
            );
            self.start_editor_work(
                pane,
                self.dialog_serial,
                editor::Action::RecoverCode,
                session,
                context,
            );
            return;
        }
        panel.opening = false;
        panel.status = result
            .err()
            .unwrap_or_else(|| "Could not open the saved file in the editor".into());
    }

    pub(super) fn finish_recent_ssh_review(
        &mut self,
        ticket: Arc<()>,
        path: &str,
        result: Result<vscode::Update, String>,
        may_open_dialog: bool,
        session: &Session,
    ) {
        let Some(panel) = self
            .recent_copies
            .as_mut()
            .filter(|panel| Arc::ptr_eq(&panel.ticket, &ticket))
        else {
            return;
        };
        panel.opening = false;
        let update = match result {
            Ok(update) => update,
            Err(error) => {
                panel.status = error;
                return;
            }
        };
        let Some(connection) = session
            .ssh_connection_at(self.generation)
            .filter(|_| may_open_dialog && self.editor.is_none())
        else {
            panel.status = "The SSH editor is unavailable. Try opening the review again.".into();
            return;
        };
        let Some((parent, name)) = recent::split_remote_file(path) else {
            panel.status = "The saved remote path is unavailable.".into();
            return;
        };
        if self.open_recent_ssh_editor(
            parent,
            name,
            update,
            BookmarkPeer::from_connection(&connection),
        ) {
            self.recent_copies = None;
        }
    }
}

impl TerminalApp {
    pub(in crate::app) fn sftp_saved_copy_origin(&self) -> Option<clipboard_paste::Origin> {
        let (tab, origin) = self.sftp_folder_context()?;
        tab.files.can_show_recent_copies().then_some(origin)
    }

    pub(in crate::app) fn can_show_offline_file_dialog(&self) -> bool {
        self.offline_copies.is_none()
            && self.saved_file_comparison.is_none()
            && self.saved_folder_comparison.is_none()
            && self.title_editor.is_none()
            && self.disconnect_review.is_none()
            && !self.clipboard.is_open()
            && !matches!(
                self.tabs.active().map(|tab| &tab.page),
                Some(Page::Terminal(tab)) if tab.files.entry_dialog_open()
                    || tab.session.frames.load().prompt.is_some()
                    || tab.session.prompts.current().is_some()
            )
    }

    pub(in crate::app) fn offline_sftp_copies_action(
        &mut self,
        action: Action,
        context: &ComponentContext<Self>,
    ) {
        match action {
            Action::Show => {
                if self.can_show_offline_file_dialog() {
                    self.keyboard.set_modal(true);
                    show_panel(
                        &mut self.offline_copies,
                        true,
                        Message::OfflineSftpCopies,
                        context,
                        recent::list_offline,
                    );
                }
            }
            Action::Open(..)
            | Action::Restore(..)
            | Action::ReviewOnSsh(..)
            | Action::CompareLive(..)
            | Action::SshReviewReady(..) => {}
            action => {
                let was_open = self.offline_copies.is_some();
                update_panel(
                    &mut self.offline_copies,
                    action,
                    Message::OfflineSftpCopies,
                    context,
                );
                if was_open && self.offline_copies.is_none() {
                    self.keyboard.set_modal(false);
                    if let Some(id) = self.tabs.active_id() {
                        self.connection_ui(id);
                    }
                }
            }
        }
    }
}

pub(super) fn connected(
    pane: u64,
    generation: u64,
) -> impl Fn(Action) -> Message + Copy + Send + 'static {
    move |action| Message::Files(FileAction::RecentCopies(pane, generation, action))
}

fn show_panel(
    current: &mut Option<Panel>,
    offline: bool,
    message: impl Fn(Action) -> Message + Copy + Send + 'static,
    context: &ComponentContext<TerminalApp>,
    read: impl FnOnce(&Path) -> Result<Files> + Send + 'static,
) {
    let panel = Panel::new(offline);
    let ticket = panel.ticket.clone();
    *current = Some(panel);
    let rejected = message(Action::Listed(
        ticket.clone(),
        Err("The working-copy reader is unavailable".into()),
    ));
    context.spawn_background_with_rejection(
        move |_| {
            let files = w11term::keys::data_dir()
                .and_then(|data| read(&data))
                .map(Arc::new)
                .map_err(|error| format!("{error:#}"));
            message(Action::Listed(ticket, files))
        },
        rejected,
    );
}

fn update_panel(
    current: &mut Option<Panel>,
    action: Action,
    message: impl Fn(Action) -> Message + Copy + Send + 'static,
    context: &ComponentContext<TerminalApp>,
) {
    if let Action::Close(ticket) = &action {
        if let Some(panel) = current
            .as_mut()
            .filter(|panel| Arc::ptr_eq(&panel.ticket, ticket))
        {
            if edit::reopen_after_close(panel) {
                panel.revision += 1;
                panel.ticket = Arc::new(());
            } else {
                *current = None;
            }
        }
        return;
    }
    let Some(panel) = current.as_mut() else {
        return;
    };
    if panel
        .local
        .as_ref()
        .and_then(|local| local.selected.as_ref())
        .is_some_and(|selected| selected.delete_confirmation.is_some())
        && !matches!(action, Action::DeleteVersion(..) | Action::BackFromLocal(_))
    {
        return;
    }
    match action {
        Action::Listed(ticket, result) if Arc::ptr_eq(&panel.ticket, &ticket) => {
            panel.files = Some(result);
            panel.refresh_hits();
        }
        Action::Filter(ticket, query)
            if Arc::ptr_eq(&panel.ticket, &ticket)
                && panel.local.is_none()
                && !panel.opening
                && panel.query != query =>
        {
            panel.query = query;
            panel.refresh_hits();
            panel.status.clear();
        }
        Action::Scope(ticket, scope)
            if Arc::ptr_eq(&panel.ticket, &ticket)
                && panel.local.is_none()
                && !panel.opening
                && panel.scope != scope =>
        {
            panel.scope = scope;
            panel.refresh_hits();
            panel.status.clear();
        }
        Action::SelectFile(ticket, query, scope, index)
            if Arc::ptr_eq(&panel.ticket, &ticket)
                && panel.local.is_none()
                && panel.query == query
                && panel.scope == scope
                && panel.selected_file != index
                && index.is_none_or(|index| index < panel.hits.indices.len()) =>
        {
            panel.selected_file = index;
            if !panel.opening {
                panel.status.clear();
            }
        }
        Action::BrowseLocal(ticket, index) => {
            let Some((file, version)) = panel.selected_result(&ticket, index) else {
                return;
            };
            let exact = version.map(|copy| copy.path.clone());
            let archived = panel.scope == Scope::Archived;
            let target = file.target.clone();
            let ticket = Arc::new(());
            panel.local = Some(LocalCopies {
                ticket: ticket.clone(),
                remote: file.path.clone(),
                origin: file.origin.clone(),
                target: target.clone(),
                catalog: None,
                selected: None,
            });
            panel.opening = true;
            panel.status = if exact.is_some() {
                "Comparing the saved version…"
            } else {
                "Finding local copies…"
            }
            .into();
            queue_local(message, ticket, context, move || {
                let Some(path) = exact else {
                    return target
                        .catalog()
                        .map(|catalog| LocalUpdate::Listed(Arc::new(catalog)));
                };
                let catalog = Arc::new(target.catalog_with(path.clone(), archived)?);
                let review = target
                    .review(&path)
                    .map(Arc::new)
                    .map_err(|error| format!("{error:#}"));
                Ok(LocalUpdate::DirectReview {
                    catalog,
                    path,
                    review,
                })
            });
        }
        Action::BackFromLocal(ticket) if !panel.opening => {
            if let Some(local) = panel.local.as_mut().filter(|local| {
                Arc::ptr_eq(&local.ticket, &ticket)
                    && local
                        .selected
                        .as_ref()
                        .is_none_or(|selected| !selected.is_editing())
            }) {
                if local.selected.take().is_none() {
                    panel.local = None;
                }
                panel.status.clear();
            }
        }
        Action::UseLocal(ticket, copy, work) if !panel.opening => {
            let Some(local) = panel
                .local
                .as_mut()
                .filter(|local| Arc::ptr_eq(&local.ticket, &ticket))
            else {
                return;
            };
            match work {
                LocalWork::Review if local.selected.is_none() => {
                    let Some(entry) = local
                        .catalog
                        .as_ref()
                        .and_then(|catalog| catalog.copies.iter().find(|entry| entry.path == copy))
                    else {
                        return;
                    };
                    local.selected = Some(LocalSelection::from_entry(entry));
                }
                LocalWork::Open | LocalWork::Save | LocalWork::Import
                    if local.selected.as_ref().is_some_and(|selected| {
                        selected.path == copy
                            && selected.merge.is_none()
                            && !selected.is_editing()
                            && !(selected.archived && matches!(work, LocalWork::Import))
                    }) => {}
                _ => return,
            }
            let target = local.target.clone();
            let owner = crate::input::window().map(|window| window.0 as usize);
            panel.opening = true;
            panel.status = match work {
                LocalWork::Review => "Comparing the saved version…",
                LocalWork::Open => "Opening the local copy…",
                LocalWork::Save => "Saving the local copy…",
                LocalWork::Import => "Importing a local version…",
            }
            .into();
            queue_local(message, ticket, context, move || match work {
                LocalWork::Review => target
                    .review(&copy)
                    .map(|review| LocalUpdate::Reviewed(Arc::new(review)))
                    .context("Could not read this saved copy"),
                LocalWork::Open => target.reopen(copy).map(|()| LocalUpdate::Opened),
                LocalWork::Save => {
                    let owner = owner.context("Window is not ready")?;
                    let saved = target.save_copy(&copy, owner)?;
                    Ok(saved.map_or(LocalUpdate::Cancelled, LocalUpdate::Saved))
                }
                LocalWork::Import => {
                    let owner = owner.context("Window is not ready")?;
                    let Some(text) = vscode::pick_import_text(owner)? else {
                        return Ok(LocalUpdate::Cancelled);
                    };
                    let (entry, catalog, review) = target.import_version(&copy, text)?;
                    Ok(LocalUpdate::NewVersion {
                        entry: Arc::new(entry),
                        catalog: Arc::new(catalog),
                        review: Arc::new(review),
                        saved: "Imported local version",
                    })
                }
            });
        }
        Action::OpenMatchingDeployment(ticket, snapshot) if !panel.opening => {
            live::open_matching(panel, ticket, snapshot, message, context);
        }
        Action::SaveLiveSnapshot(ticket, snapshot) if !panel.opening => {
            live::save_snapshot(panel, ticket, snapshot, message, context);
        }
        Action::SaveComparison(ticket, path) if !panel.opening => {
            let Some(report) = panel
                .local
                .as_ref()
                .filter(|local| Arc::ptr_eq(&local.ticket, &ticket))
                .and_then(|local| export::Report::capture(local, &path))
            else {
                return;
            };
            let owner = crate::input::window().map(|window| window.0 as usize);
            panel.opening = true;
            panel.status = "Saving the comparison…".into();
            queue_local(message, ticket, context, move || {
                let Some(path) = report.save(owner.context("Window is not ready")?)? else {
                    return Ok(LocalUpdate::Cancelled);
                };
                Ok(LocalUpdate::ComparisonSaved(path))
            });
        }
        Action::CreateRollback(ticket, path) if !panel.opening => {
            let Some(local) = panel
                .local
                .as_ref()
                .filter(|local| Arc::ptr_eq(&local.ticket, &ticket))
            else {
                return;
            };
            let Some(review) = local
                .selected
                .as_ref()
                .filter(|selected| selected.path == path)
                .and_then(LocalSelection::rollback_source)
                .cloned()
            else {
                return;
            };
            let target = local.target.clone();
            panel.opening = true;
            panel.status = "Saving a rollback version…".into();
            queue_local(message, ticket, context, move || {
                let (entry, catalog, review) = target.create_rollback(&path, &review)?;
                Ok(LocalUpdate::NewVersion {
                    entry: Arc::new(entry),
                    catalog: Arc::new(catalog),
                    review: Arc::new(review),
                    saved: "Saved rollback copy",
                })
            });
        }
        Action::RefreshReview(ticket, path) if !panel.opening => {
            let Some(local) = panel
                .local
                .as_ref()
                .filter(|local| Arc::ptr_eq(&local.ticket, &ticket))
            else {
                return;
            };
            let Some(selected) = local.selected.as_ref().filter(|selected| {
                selected.path == path && selected.merge.is_none() && !selected.is_editing()
            }) else {
                return;
            };
            let target = local.target.clone();
            let archived = selected.archived;
            let baseline = selected
                .saved_comparison()
                .map(|comparison| comparison.baseline.clone());
            let previous = selected.review.is_some()
                && selected
                    .saved_comparison()
                    .is_none_or(|comparison| comparison.snapshot.is_some());
            panel.opening = true;
            panel.status = "Refreshing the saved-copy review…".into();
            queue_local(message, ticket, context, move || {
                let refresh = || -> Result<LocalUpdate> {
                    let (entry, review) = target.refresh_review(&path, archived)?;
                    let comparison = baseline
                        .as_ref()
                        .map(|baseline| target.compare(baseline, &path, &review).map(Arc::new))
                        .transpose()?;
                    Ok(LocalUpdate::Refreshed {
                        entry: Arc::new(entry),
                        review: Arc::new(review),
                        comparison,
                    })
                };
                refresh().context(if previous {
                    "Could not refresh the review. The previous snapshot is still shown."
                } else {
                    "Could not refresh the saved-copy review."
                })
            });
        }
        Action::SelectBaseline(ticket, path, baseline) if !panel.opening => {
            let Some(local) = panel
                .local
                .as_mut()
                .filter(|local| Arc::ptr_eq(&local.ticket, &ticket))
            else {
                return;
            };
            let Some(selected) = local.selected.as_mut().filter(|selected| {
                selected.path == path
                    && (!selected.archived || baseline.is_none())
                    && selected.merge.is_none()
                    && !selected.is_editing()
            }) else {
                return;
            };
            let Some(review) = selected.review.clone() else {
                return;
            };
            if selected.comparison.is_none() && baseline.is_none() {
                return;
            }
            let Some(baseline) = baseline else {
                selected.comparison = None;
                panel.status.clear();
                return;
            };
            if selected
                .saved_comparison()
                .is_some_and(|comparison| comparison.baseline == baseline)
            {
                return;
            }
            if baseline == path
                || !local
                    .catalog
                    .as_ref()
                    .is_some_and(|catalog| catalog.copies.iter().any(|copy| copy.path == baseline))
            {
                return;
            }
            selected.comparison = Some(Comparison::Saved(SavedComparison {
                baseline: baseline.clone(),
                snapshot: None,
            }));
            panel.opening = true;
            panel.status = "Comparing saved copies…".into();
            let target = local.target.clone();
            queue_local(message, ticket, context, move || {
                target
                    .compare(&baseline, &path, &review)
                    .map(|comparison| LocalUpdate::Compared(Arc::new(comparison)))
            });
        }
        Action::Merge(ticket, action) if !panel.opening => {
            merge::start(panel, ticket, action, message, context);
        }
        Action::Edit(ticket, action) if !panel.opening => {
            if edit::start(panel, ticket, action, message, context) {
                *current = None;
            }
        }
        Action::Name(ticket, action) if !panel.opening => {
            names::update(panel, ticket, action, message, context);
        }
        Action::ShowVersionActions(ticket, path, show) if !panel.opening => {
            if let Some(selected) = panel
                .local
                .as_mut()
                .filter(|local| Arc::ptr_eq(&local.ticket, &ticket))
                .and_then(|local| local.selected.as_mut())
                .filter(|selected| selected.path == path)
            {
                selected.show_actions = show;
            }
        }
        Action::SetArchived(ticket, path, archived) if !panel.opening => {
            let Some(local) = panel.local.as_ref().filter(|local| {
                Arc::ptr_eq(&local.ticket, &ticket)
                    && local.selected.as_ref().is_some_and(|selected| {
                        selected.path == path
                            && selected.archived != archived
                            && !selected.is_editing()
                            && selected.merge.is_none()
                    })
            }) else {
                return;
            };
            let target = local.target.clone();
            panel.opening = true;
            panel.status = if archived {
                "Archiving the version…"
            } else {
                "Returning the version to active copies…"
            }
            .into();
            queue_local(message, ticket, context, move || {
                let entry = target.set_archived(path, archived)?;
                Ok(LocalUpdate::ArchiveChanged(Arc::new(entry)))
            });
        }
        Action::DeleteVersion(ticket, action) if !panel.opening => {
            deletion::update(panel, ticket, action, message, context);
        }
        Action::LocalReady(ticket, result) => {
            let Some(local) = panel
                .local
                .as_mut()
                .filter(|local| Arc::ptr_eq(&local.ticket, &ticket))
            else {
                return;
            };
            panel.opening = false;
            if let Some(edit) = local
                .selected
                .as_mut()
                .and_then(|selected| selected.edit.as_mut())
            {
                edit.work_finished();
            }
            match result {
                Ok(LocalUpdate::Listed(catalog)) => {
                    local.catalog = Some(catalog);
                    panel.status.clear();
                }
                Ok(LocalUpdate::Reviewed(review)) => {
                    if let Some(selected) = &mut local.selected {
                        selected.review = Some(review);
                    }
                    panel.status.clear();
                }
                Ok(LocalUpdate::DirectReview {
                    catalog,
                    path,
                    review,
                }) => {
                    local.selected =
                        catalog
                            .copies
                            .iter()
                            .find(|entry| entry.path == path)
                            .map(|entry| {
                                let mut selected = LocalSelection::from_entry(entry);
                                selected.review = review.as_ref().ok().cloned();
                                selected
                            });
                    local.catalog = Some(catalog);
                    panel.status = review.err().unwrap_or_default();
                }
                Ok(LocalUpdate::Compared(snapshot)) => {
                    if let Some(selected) = &mut local.selected
                        && let Some(Comparison::Saved(comparison)) = &mut selected.comparison
                        && comparison.baseline == snapshot.baseline.path
                    {
                        comparison.snapshot = Some(snapshot.clone());
                        local.update_catalog_entry(&snapshot.baseline);
                        let digest = local.target.digest.clone();
                        panel.update_index(&digest, &snapshot.baseline);
                    }
                    panel.status.clear();
                }
                Ok(LocalUpdate::LiveCompared(snapshot)) => {
                    if let Some(selected) = &mut local.selected
                        && let Some(Comparison::Live(current)) = &mut selected.comparison
                    {
                        *current = Some(snapshot);
                        panel.status.clear();
                    }
                }
                Ok(LocalUpdate::Refreshed {
                    entry,
                    review,
                    comparison,
                }) => {
                    let Some(selected) = local
                        .selected
                        .as_mut()
                        .filter(|selected| selected.path == entry.path)
                    else {
                        return;
                    };
                    selected.label.clone_from(&entry.label);
                    selected.name.clone_from(&entry.name);
                    selected.deployed = entry.deployed_at.is_some();
                    selected.review = Some(review);
                    selected.comparison = comparison.as_ref().map(|snapshot| {
                        Comparison::Saved(SavedComparison {
                            baseline: snapshot.baseline.path.clone(),
                            snapshot: Some(snapshot.clone()),
                        })
                    });
                    local.update_catalog_entry(&entry);
                    if let Some(snapshot) = &comparison {
                        local.update_catalog_entry(&snapshot.baseline);
                    }
                    let digest = local.target.digest.clone();
                    panel.update_index(&digest, &entry);
                    if let Some(snapshot) = &comparison {
                        panel.update_index(&digest, &snapshot.baseline);
                    }
                    panel.status = "Refreshed the review from the saved files.".into();
                }
                Ok(LocalUpdate::Merge(update)) => merge::finish(local, &mut panel.status, update),
                Ok(LocalUpdate::Editing(source)) => {
                    if let Some(selected) = &mut local.selected {
                        selected.edit = Some(edit::State::new(source));
                    }
                    panel.status.clear();
                }
                Ok(LocalUpdate::Named(named)) => {
                    if let Some(selected) = local
                        .selected
                        .as_mut()
                        .filter(|selected| selected.path == named.path)
                    {
                        selected.name.clone_from(&named.name);
                        selected.label.clone_from(&named.label);
                        selected.deployed = named.deployed_at.is_some();
                        selected.naming = None;
                        panel.status = if named.name.is_some() {
                            "Version name saved."
                        } else {
                            "Version name cleared."
                        }
                        .into();
                    }
                    local.update_catalog_entry(&named);
                    let digest = local.target.digest.clone();
                    panel.update_index(&digest, &named);
                }
                Ok(LocalUpdate::ArchiveChanged(entry)) => {
                    let digest = local.target.digest.clone();
                    panel.local = None;
                    panel.update_index(&digest, &entry);
                    panel.status = if entry.archived {
                        "Version archived. Find it under Archived versions."
                    } else {
                        "Version returned to active copies."
                    }
                    .into();
                }
                Ok(LocalUpdate::Deleted(path)) => {
                    if let Some(Ok(files)) = &mut panel.files {
                        Arc::make_mut(files).remove_version(&local.target.digest, &path);
                    }
                    panel.local = None;
                    panel.refresh_hits();
                    panel.status = "Archived version deleted.".into();
                }
                Ok(LocalUpdate::NewVersion {
                    entry,
                    catalog,
                    review,
                    saved,
                }) => {
                    let mut selected = LocalSelection::from_entry(&entry);
                    selected.review = Some(review);
                    local.selected = Some(selected);
                    let digest = local.target.digest.clone();
                    local.catalog = Some(catalog);
                    panel.status = format!("{saved} to {}", entry.path.display());
                    panel.update_index(&digest, &entry);
                }
                Ok(LocalUpdate::Opened) => {
                    panel.status = "Opened in VS Code. Choose Refresh review after saving.".into();
                }
                Ok(LocalUpdate::Saved(path)) => {
                    panel.status = format!("Saved local copy to {}", path.display());
                }
                Ok(LocalUpdate::ComparisonSaved(path)) => {
                    panel.status = format!("Saved comparison to {}", path.display());
                }
                Ok(LocalUpdate::Cancelled) => panel.status.clear(),
                Err(error) => panel.status = error,
            }
        }
        _ => {}
    }
}

fn queue_local(
    message: impl Fn(Action) -> Message + Copy + Send + 'static,
    ticket: Arc<()>,
    context: &ComponentContext<TerminalApp>,
    work: impl FnOnce() -> Result<LocalUpdate> + Send + 'static,
) {
    let result = move |ticket, update| message(Action::LocalReady(ticket, update));
    let rejected = result(
        ticket.clone(),
        Err("The working-copy reader is unavailable".into()),
    );
    context.spawn_background_with_rejection(
        move |_| result(ticket, work().map_err(|error| format!("{error:#}"))),
        rejected,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_entry_can_open_a_closed_drawer_and_preserves_a_stashed_editor() {
        let mut files = FileDrawer::default();
        assert!(files.can_show_recent_copies());
        assert!(!files.can_browse_recent_copies());
        files.open_recovered_editor("/work".into(), "draft");
        files.editor_action(files.dialog_serial, editor::Action::Close);
        assert!(!files.busy());
        assert!(!files.can_show_recent_copies());
    }

    #[test]
    fn filter_searches_past_the_first_page_and_preserves_remote_spelling() -> Result<()> {
        let peer: BookmarkPeer = serde_json::from_value(serde_json::json!({
            "host": "west.example", "user": "alice", "port": 2222, "fingerprint": "SHA256:host",
        }))?;
        let file = |path: String, origin| -> Result<SavedFile> {
            let target = Arc::new(LocalTarget::new(Path::new("data"), &peer, &path)?);
            Ok(SavedFile {
                path,
                modified: None,
                origin,
                target,
                copies: vec![CopyEntry {
                    path: PathBuf::new(),
                    action: vscode::CopyAction::Local,
                    label: String::new(),
                    name: None,
                    modified: None,
                    archived: false,
                    deployed_at: None,
                }],
            })
        };
        let mut files = Files {
            paths: (0..70)
                .map(|index| file(format!("/var/current/report-{index}.txt"), None))
                .collect::<Result<_>>()?,
            scan_limited: false,
        };
        let original = "/etc/production/deploy [雪].sh";
        files
            .paths
            .push(file("/etc/archive/deploy.sh".into(), None)?);
        files.paths.push(file(
            original.into(),
            Some(peer.destination_label().into()),
        )?);

        let default = search_paths(&files, "");
        assert_eq!(default.total, 72);
        assert_eq!(
            default.indices,
            (0..MAX_VISIBLE_FILES).map(Hit::file).collect::<Vec<_>>()
        );

        let matches = search_paths(&files, "^/etc dply !archive");
        assert_eq!(matches.total, 1);
        assert_eq!(files.paths[matches.indices[0].file].path, original);
        assert_eq!(search_paths(&files, "雪").indices, matches.indices);
        assert_eq!(
            search_paths(&files, "west.example dply").indices,
            matches.indices
        );
        assert_eq!(search_paths(&files, "^/tmp").total, 0);
        Ok(())
    }

    #[test]
    fn named_search_ranks_each_version_and_keeps_destinations_distinct() -> Result<()> {
        let file = |host: &str, names: &[(Option<&str>, u64, bool)]| -> Result<SavedFile> {
            let peer: BookmarkPeer = serde_json::from_value(serde_json::json!({
                "host": host, "user": "alice", "port": 22, "fingerprint": "SHA256:host",
            }))?;
            let path = "/etc/deploy.sh";
            Ok(SavedFile {
                path: path.into(),
                modified: None,
                origin: Some(peer.destination_label().into()),
                target: Arc::new(LocalTarget::new(Path::new("data"), &peer, path)?),
                copies: names
                    .iter()
                    .map(|&(name, time, archived)| CopyEntry {
                        path: PathBuf::from(time.to_string()),
                        action: vscode::CopyAction::Local,
                        label: name.unwrap_or_default().into(),
                        name: name.map(str::to_owned),
                        modified: Some(std::time::UNIX_EPOCH + Duration::from_secs(time)),
                        archived,
                        deployed_at: None,
                    })
                    .collect(),
            })
        };
        let files = Files {
            paths: vec![
                file(
                    "west.example",
                    &[
                        (Some("First draft"), 1, false),
                        (Some("Before deploy 雪"), 3, false),
                        (None, 5, true),
                    ],
                )?,
                file("east.example", &[(Some("Before deploy 雪"), 4, false)])?,
                file("archive.example", &[(Some("Before deploy 雪"), 6, true)])?,
            ],
            scan_limited: false,
        };
        let version = |file, version| Hit {
            file,
            version: Some(version),
        };
        assert_eq!(
            search_versions(&files, "", Scope::Named).indices,
            [version(1, 0), version(0, 1), version(0, 0)]
        );
        assert_eq!(
            search_versions(&files, "^/etc west.example 雪", Scope::Named).indices,
            [version(0, 1)]
        );
        assert_eq!(
            search_versions(&files, "bef dply !west.example", Scope::Named).indices,
            [version(1, 0)]
        );
        assert_eq!(search_versions(&files, "unmatched", Scope::Named).total, 0);
        assert_eq!(
            search_versions(&files, "dply", Scope::Archived).indices,
            [version(2, 0), version(0, 2)]
        );
        assert_eq!(
            search_versions(&files, "west.example dply", Scope::Archived).indices,
            [version(0, 2)]
        );
        assert_eq!(
            search_paths(&files, "").indices,
            [Hit::file(0), Hit::file(1)]
        );
        Ok(())
    }
}
