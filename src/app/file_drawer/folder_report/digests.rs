use super::*;
use std::collections::BTreeSet;
use w11term::sftp::{FILE_VERIFICATION_LIMIT, valid_comparison_file_path};

const PAGE_SIZE: usize = 40;

#[derive(Clone)]
pub enum Action {
    Query(String),
    Select(usize, bool),
    Previous,
    Next,
    Calculate,
    Save,
}

enum Phase {
    Selecting,
    Hashing,
    Ready(Arc<FolderInventory>),
}

pub(super) struct Capture {
    reference: Arc<FolderInventory>,
    endpoint: String,
    paths: Vec<String>,
    query: String,
    matches: Vec<usize>,
    selected: BTreeSet<usize>,
    page: usize,
    phase: Phase,
    error: Option<String>,
}

impl Capture {
    fn new(reference: Arc<FolderInventory>, endpoint: String) -> Self {
        let paths: Vec<_> = reference
            .entries
            .iter()
            .filter(|(path, entry)| {
                entry.is_file()
                    && entry
                        .size
                        .is_none_or(|size| size <= FILE_VERIFICATION_LIMIT)
                    && valid_comparison_file_path(path)
            })
            .map(|(path, _)| path.clone())
            .collect();
        Self {
            reference,
            endpoint,
            matches: (0..paths.len()).collect(),
            paths,
            query: String::new(),
            selected: BTreeSet::new(),
            page: 0,
            phase: Phase::Selecting,
            error: None,
        }
    }

    fn filter(&mut self, query: String) {
        if self.query == query {
            return;
        }
        self.query = query;
        self.page = 0;
        self.matches.clear();
        if self.query.is_empty() {
            self.matches.extend(0..self.paths.len());
        } else if self.query.chars().nth(4096).is_none()
            && let Ok(pattern) = regex::RegexBuilder::new(&regex::escape(&self.query))
                .case_insensitive(true)
                .build()
        {
            self.matches.extend(
                self.paths
                    .iter()
                    .enumerate()
                    .filter_map(|(index, path)| pattern.is_match(path).then_some(index)),
            );
        }
    }

    fn update(&mut self, action: Action) -> Option<Operation> {
        if !matches!(self.phase, Phase::Selecting) {
            return None;
        }
        match action {
            Action::Query(query) => self.filter(query),
            Action::Select(index, true) if index < self.paths.len() => {
                self.selected.insert(index);
            }
            Action::Select(index, false) => {
                self.selected.remove(&index);
            }
            Action::Previous => self.page = self.page.saturating_sub(1),
            Action::Next if (self.page + 1) * PAGE_SIZE < self.matches.len() => self.page += 1,
            Action::Calculate if !self.selected.is_empty() => {
                self.error = None;
                self.phase = Phase::Hashing;
                return Some(Operation::HashFolderReference {
                    reference: self.reference.clone(),
                    sha256_paths: self
                        .selected
                        .iter()
                        .map(|&index| self.paths[index].clone())
                        .collect(),
                });
            }
            _ => {}
        }
        None
    }

    pub(super) fn finish(&mut self, reply: Result<Value, String>, stopped: bool) {
        if !matches!(self.phase, Phase::Hashing) {
            return;
        }
        let result = if stopped {
            Err("Folder reference hashing stopped".into())
        } else {
            reply.and_then(|value| serde_json::from_value(value).map_err(|error| error.to_string()))
        };
        match result {
            Ok(inventory) => self.phase = Phase::Ready(Arc::new(inventory)),
            Err(error) => {
                self.phase = Phase::Selecting;
                self.error = Some(error);
            }
        }
    }

    pub(super) fn dialog(
        &self,
        context: &ViewContext<TerminalApp>,
        message: impl Fn(super::Action) -> Message + Copy + 'static,
        stopping: bool,
        picker_active: bool,
    ) -> View {
        let dispatch = move |action| message(super::Action::ArchiveDigests(action));
        let button = |label: &'static str, enabled, action: Action| {
            Button::new()
                .is_enabled(enabled)
                .on_click(context.callback(move |_| dispatch(action.clone())))
                .content(label)
        };
        let mut fields = vec![KeyedView::new(
            "source",
            TextBlock::new()
                .text(format!("{}  {}", self.endpoint, self.reference.root))
                .text_wrapping(TextWrapping::Wrap),
        )];
        match &self.phase {
            Phase::Selecting => {
                let first = self.page * PAGE_SIZE;
                let last = (first + PAGE_SIZE).min(self.matches.len());
                fields.push(KeyedView::new(
                    "filter",
                    TextBox::new()
                        .automation_name("Filter captured paths")
                        .placeholder_text("Filter captured paths")
                        .text(&self.query)
                        .on_text_changed(
                            context.callback(move |query| dispatch(Action::Query(query))),
                        ),
                ));
                fields.push(KeyedView::new(
                    "selection",
                    TextBlock::new().text(format!("{} files selected", self.selected.len())),
                ));
                if first == last {
                    fields.push(KeyedView::new(
                        "empty",
                        TextBlock::new().text(if self.paths.is_empty() {
                            "No regular files fit the 32 MiB per-file limit."
                        } else {
                            "No captured paths match."
                        }),
                    ));
                } else {
                    fields.push(KeyedView::new(
                        "paths",
                        ScrollViewer::new()
                            .max_height(232.0)
                            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                            .content(StackPanel::new().keyed_children(
                                self.matches[first..last].iter().map(|&index| {
                                    let path = &self.paths[index];
                                    KeyedView::new(
                                        path.as_str(),
                                        CheckBox::new()
                                            .automation_name(format!("Include SHA-256 for {path}"))
                                            .is_checked(self.selected.contains(&index))
                                            .on_is_checked_changed(context.callback(
                                                move |checked| {
                                                    dispatch(Action::Select(index, checked))
                                                },
                                            ))
                                            .content(
                                                TextBlock::new()
                                                    .text(path)
                                                    .text_wrapping(TextWrapping::Wrap),
                                            ),
                                    )
                                }),
                            )),
                    ));
                }
                if self.matches.len() > PAGE_SIZE {
                    fields.push(KeyedView::new(
                        "page",
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(6.0)
                            .children((
                                button("Previous", first > 0, Action::Previous),
                                button("Next", last < self.matches.len(), Action::Next),
                                TextBlock::new().text(format!(
                                    "{}–{} of {}",
                                    first + 1,
                                    last,
                                    self.matches.len()
                                )),
                            )),
                    ));
                }
                fields.push(KeyedView::new(
                    "calculate",
                    button(
                        "Calculate SHA-256",
                        !self.selected.is_empty(),
                        Action::Calculate,
                    ),
                ));
            }
            Phase::Hashing => {
                fields.push(KeyedView::new(
                    "progress",
                    TextBlock::new().text(if stopping {
                        "Stopping SHA-256 capture…".into()
                    } else {
                        format!("Calculating SHA-256 for {} files…", self.selected.len())
                    }),
                ));
                fields.push(KeyedView::new(
                    "stop",
                    Button::new()
                        .is_enabled(!stopping)
                        .on_click(context.callback(move |_| message(super::Action::Stop)))
                        .content("Stop hashing"),
                ));
            }
            Phase::Ready(inventory) => {
                fields.push(KeyedView::new(
                    "ready",
                    TextBlock::new()
                        .text(format!("{} SHA-256 digests ready", inventory.sha256.len())),
                ));
                fields.push(KeyedView::new(
                    "save",
                    button("Save folder reference…", !picker_active, Action::Save),
                ));
            }
        }
        if let Some(error) = &self.error {
            fields.push(KeyedView::new(
                "error",
                TextBlock::new()
                    .text(error)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        ContentDialog::new()
            .title("Save folder reference with SHA-256")
            .close_button_text("Cancel")
            .is_open(true)
            .on_closed(context.callback(move |_| message(super::Action::Close)))
            .content(
                StackPanel::new()
                    .min_width(340.0)
                    .spacing(8.0)
                    .keyed_children(fields),
            )
    }

    pub(super) fn save_failed(&mut self, error: String) {
        self.error = Some(error);
    }
}

impl FileDrawer {
    pub(in crate::app::file_drawer) fn start_folder_digest_archive(
        &mut self,
        session: &Session,
        revision: u64,
        expected: &Weak<FolderInventory>,
    ) -> Result<()> {
        if !self.can_report_folder(revision) {
            return Ok(());
        }
        let Some(reference) = self
            .pinnable_folder_reference()
            .filter(|reference| Arc::as_ptr(reference) == expected.as_ptr())
            .cloned()
        else {
            return Ok(());
        };
        let connection = session
            .ssh_connection_at(self.generation)
            .context("The SSH destination is unavailable")?;
        let endpoint = BookmarkPeer::from_connection(&connection).destination_label();
        self.begin_folder_report(Kind::Reference, reference.root.clone());
        if let Some(panel) = &mut self.folder_report {
            panel.digest_archive = Some(Capture::new(reference, endpoint));
        }
        Ok(())
    }

    pub(in crate::app::file_drawer) fn folder_reference_digest_action(
        &mut self,
        pane: u64,
        session: &Session,
        serial: u64,
        action: Action,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        if self.pending.is_some() || self.picking.is_some() {
            return Ok(());
        }
        let Some(panel) = self
            .folder_report
            .as_mut()
            .filter(|panel| panel.serial == serial)
        else {
            return Ok(());
        };
        let Some(capture) = &mut panel.digest_archive else {
            return Ok(());
        };
        if matches!(action, Action::Save) {
            if let Phase::Ready(inventory) = &capture.phase {
                let reference = (inventory.clone(), Some(capture.endpoint.clone()));
                self.launch_folder_reference_picker(pane, Some(reference), context)?;
            }
        } else if let Some(operation) = capture.update(action) {
            panel.cancel = TransferCancel::default();
            if let Err(error) = self.job(
                pane,
                session,
                operation,
                Step::FolderReport(serial),
                context,
            ) {
                self.finish_folder_report(serial, Err(format!("{error:#}")));
            }
        }
        Ok(())
    }
}
