use super::{
    text_draft::{DraftInput, InputAction, TextDraft},
    vscode::{CopyAction, MergeCandidate},
    *,
};
use crate::app::text_diff::{MergePlan, Side};

pub(super) mod conflict;
use conflict::{ChoiceAction, Labels, Resolution};

pub(super) struct Editor {
    id: u64,
    generation: u64,
    parent: String,
    name: String,
    original: Option<String>,
    source_position: Option<SourcePosition>,
    peer: Option<BookmarkPeer>,
    draft: TextDraft,
    open: bool,
    // Each opening gets new callbacks; a delayed Closed from the old dialog is inert.
    serial: u64,
    mode: Mode,
    working_copy: Option<PathBuf>,
    work_pending: Option<EditorWork>,
    sftp_pending: bool,
    keep_deployed_copy: bool,
    status: String,
    input: DraftInput,
}

struct EditorWork {
    ticket: Arc<()>,
    generation: Option<u64>,
}

enum Mode {
    Edit,
    SaveAs(String),
    ConfirmDiscard,
    External,
    Recovery {
        catalog: Arc<vscode::Catalog>,
        selected: Option<usize>,
    },
    Review(Arc<vscode::Review>),
    Resolve(Box<Resolution>),
}

#[derive(Clone)]
pub enum Action {
    Mounted,
    Text(String),
    Save,
    Refresh,
    SaveAs,
    OpenCode,
    RecoverCode,
    SelectCodeCopy(Arc<vscode::Catalog>, usize),
    BrowseCodeCopy,
    ImportCodeCopy,
    ReviewCode,
    SaveReviewLocally,
    KeepDeployedCopy(bool),
    UploadCode,
    ChooseConflict(Arc<MergePlan>, usize, Side),
    VisitConflict(Arc<MergePlan>, usize),
    ReviewResolved,
    UseCodeInEditor,
    Name(String),
    Create,
    Back,
    ConfirmDiscard,
    Discard,
    Close,
}

pub(super) struct Save {
    id: u64,
    parent: String,
    name: String,
    new_file: bool,
    pub(super) deployment: Option<Arc<vscode::deployment::Prepared>>,
}

pub(super) struct Refresh {
    id: u64,
    generation: u64,
    original: String,
    draft: String,
}

impl Save {
    fn success(&self) -> String {
        format!(
            "{} {}",
            if self.new_file { "Created" } else { "Saved" },
            self.name
        )
    }
}

impl Editor {
    fn working_copy_position(&self, text: &str) -> Option<SourcePosition> {
        self.source_position
            .filter(|_| self.original.as_deref() == Some(text))
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn stash(&mut self) {
        self.open = false;
        if !matches!(self.mode, Mode::Review(_) | Mode::Resolve(_)) {
            self.mode = if self.working_copy.is_some() {
                Mode::External
            } else {
                Mode::Edit
            };
        }
        self.input.reset();
    }

    fn return_to_edit(&mut self) {
        self.mode = Mode::Edit;
        self.working_copy = None;
        self.status.clear();
        self.input.reset();
    }

    fn changed_connection_message(&self) -> &'static str {
        match self.original {
            Some(_) => {
                "The SSH connection changed. Copy this draft or reopen the remote file to edit it."
            }
            None => {
                "The SSH connection changed. Copy this draft and start a new text file on the current connection."
            }
        }
    }

    fn prepare_save(&mut self, generation: u64, new_file: bool) -> Result<(Save, Operation)> {
        ensure!(
            self.generation == generation,
            "{}",
            self.changed_connection_message()
        );
        let (name, original) = match (&self.mode, new_file, self.original.as_ref()) {
            (Mode::Edit, false, Some(original)) => (&self.name, Some(original)),
            (Mode::Review(review), false, Some(original)) if review.changed => {
                (&self.name, Some(original))
            }
            (Mode::Edit, true, None) => (&self.name, None),
            (Mode::SaveAs(name), true, Some(_)) => (name, None),
            _ => bail!("Choose a save action first"),
        };
        let path = entry_path(&self.parent, name)?;
        let text = match &self.mode {
            Mode::Review(review) => review.draft.contents(),
            _ => self.draft.contents(),
        };
        ensure!(
            text.len() <= w11term::sftp::TEXT_PREVIEW_MAX_BYTES && !text.contains('\0'),
            "Save supports UTF-8 text up to 256 KiB without NUL bytes"
        );
        let operation = Operation::SaveText {
            path,
            original: original.cloned(),
            text,
        };
        self.sftp_pending = true;
        self.status = format!("Saving {name}…");
        self.input.invalidate();
        Ok((
            Save {
                id: self.id,
                parent: self.parent.clone(),
                name: name.clone(),
                new_file,
                deployment: None,
            },
            operation,
        ))
    }

    pub(super) fn failed(&mut self, error: String) {
        self.status = error;
        self.sftp_pending = false;
        self.input.invalidate();
    }

    fn prepare_refresh(&mut self, generation: u64) -> Result<(Refresh, Operation)> {
        ensure!(
            self.generation == generation,
            "{}",
            self.changed_connection_message()
        );
        let original = self
            .original
            .clone()
            .context("Open an existing remote file")?;
        let draft = match &self.mode {
            Mode::Edit => self.draft.contents(),
            Mode::Review(review) => review.draft.contents(),
            _ => bail!("Return to the draft before refreshing"),
        };
        ensure!(
            draft.len() <= w11term::sftp::TEXT_PREVIEW_MAX_BYTES && !draft.contains('\0'),
            "Refresh supports UTF-8 drafts up to 256 KiB without NUL bytes"
        );
        let path = entry_path(&self.parent, &self.name)?;
        self.sftp_pending = true;
        self.status = "Reading the current remote file…".into();
        self.input.invalidate();
        Ok((
            Refresh {
                id: self.id,
                generation,
                original,
                draft,
            },
            Operation::PreviewText { path },
        ))
    }

    fn accept_refresh(&mut self, current: String, review: Arc<vscode::Review>) {
        // Adopt both snapshots together. A plain Save after closing the
        // review must still compare the merged draft with the refreshed file.
        self.return_to_edit();
        self.original = Some(current);
        self.source_position = None;
        self.draft = review.draft.clone();
        if self.open {
            self.status = "Refreshed the remote file and merged the draft.".into();
            self.mode = Mode::Review(review);
        }
    }

    fn start_resolution(&mut self, current: String, plan: Arc<MergePlan>) {
        let previous = std::mem::replace(&mut self.mode, Mode::Edit);
        self.mode = Mode::Resolve(Box::new(Resolution::new(current, plan, previous)));
        self.status.clear();
    }

    fn leave_resolution(&mut self) {
        if let Mode::Resolve(resolution) = &mut self.mode {
            self.mode = std::mem::replace(&mut resolution.previous, Mode::Edit);
            self.status.clear();
            self.input.invalidate();
        }
    }

    fn start_work(
        &mut self,
        pane: u64,
        generation: Option<u64>,
        status: &str,
        request: impl FnOnce() -> Result<vscode::Update> + Send + 'static,
        context: &ComponentContext<TerminalApp>,
    ) {
        let ticket = Arc::new(());
        let id = self.id;
        self.work_pending = Some(EditorWork {
            ticket: ticket.clone(),
            generation,
        });
        self.status = status.into();
        self.input.invalidate();
        let rejected = Message::Files(FileAction::EditorWorkReady(
            pane,
            id,
            ticket.clone(),
            Err("The text editor worker is unavailable".into()),
        ));
        context.spawn_background_with_rejection(
            move |_| {
                Message::Files(FileAction::EditorWorkReady(
                    pane,
                    id,
                    ticket,
                    request().map_err(|error| format!("{error:#}")),
                ))
            },
            rejected,
        );
    }

    fn recovery(&self, session: &Session, original: &str) -> Result<vscode::Recovery> {
        let connection = session
            .ssh_connection_at(self.generation)
            .context("The SSH connection changed. Reopen the remote file to continue.")?;
        self.recovery_for(&BookmarkPeer::from_connection(&connection), original)
    }

    fn recovery_for(&self, peer: &BookmarkPeer, original: &str) -> Result<vscode::Recovery> {
        let path = entry_path(&self.parent, &self.name)?;
        vscode::Recovery::new(
            &w11term::keys::data_dir()?,
            peer,
            &path,
            &self.name,
            original,
        )
    }

    pub(super) fn dialog(
        &self,
        pane: u64,
        generation: u64,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let serial = self.serial;
        let message = move |action| Message::Files(FileAction::TextEditor(pane, serial, action));
        let button = |label: &str, enabled: bool, action: Action| {
            Button::new()
                .automation_name(label)
                .is_enabled(enabled)
                .on_click(context.callback(move |_| message(action.clone())))
                .content(label)
        };
        let available = !self.sftp_pending && self.work_pending.is_none();
        let input = || {
            self.input.view(
                &self.draft,
                ("File text", "sftp-editor-text"),
                available,
                move |action| {
                    message(match action {
                        InputAction::Mounted => Action::Mounted,
                        InputAction::Text(text) => Action::Text(text),
                    })
                },
                context,
            )
        };
        let writable = self.input.ready() && self.generation == generation && available;
        let mut fields = vec![
            KeyedView::new(
                "path",
                TextBlock::new()
                    .text(&self.parent)
                    .text_wrapping(TextWrapping::Wrap),
            ),
            KeyedView::new(
                "document",
                match &self.mode {
                    Mode::External => TextBlock::new()
                        .text(
                            "Save the working copy in VS Code, then review the saved changes here.",
                        )
                        .text_wrapping(TextWrapping::Wrap)
                        .into(),
                    Mode::Recovery { catalog, selected } => {
                        let mut content = Vec::new();
                        if catalog.copies.is_empty() {
                            content.push(KeyedView::new(
                                "empty",
                                TextBlock::new()
                                    .text("No saved VS Code copies found for this file."),
                            ));
                        } else {
                            let source = catalog.clone();
                            content.push(KeyedView::new(
                                "copies",
                                ComboBox::new()
                                    .automation_name("Saved VS Code copies")
                                    .placeholder_text("Choose a saved copy")
                                    .items_source(
                                        catalog.copies.iter().map(|copy| copy.label.as_str()),
                                    )
                                    .selected_index(*selected)
                                    .is_enabled(available)
                                    .on_selection_changed(context.callback(
                                        move |index: Option<usize>| {
                                            index.map_or(Message::ControlIdle, |index| {
                                                message(Action::SelectCodeCopy(
                                                    source.clone(),
                                                    index,
                                                ))
                                            })
                                        },
                                    )),
                            ));
                        }
                        if let Some(copy) = selected.and_then(|index| catalog.copies.get(index)) {
                            content.push(KeyedView::new(
                                "copy-path",
                                TextBlock::new()
                                    .automation_name("Saved VS Code copy path")
                                    .is_text_selection_enabled(true)
                                    .text_wrapping(TextWrapping::Wrap)
                                    .text(copy.path.to_string_lossy()),
                            ));
                            if copy.action != CopyAction::Review {
                                content.push(KeyedView::new(
                                    "changed",
                                    TextBlock::new()
                                        .text(if copy.action == CopyAction::Merge {
                                            "Merge separate edits and review the result before uploading."
                                        } else {
                                            "Open the local copy in VS Code to merge your edits."
                                        })
                                        .text_wrapping(TextWrapping::Wrap),
                                ));
                            }
                        }
                        if catalog.limited {
                            content.push(KeyedView::new(
                                "limited",
                                TextBlock::new()
                                    .text("Use Browse to open a copy outside this list.")
                                    .text_wrapping(TextWrapping::Wrap),
                            ));
                        }
                        StackPanel::new().spacing(8.0).keyed_children(content)
                    }
                    Mode::Review(review) => review.view(),
                    Mode::Resolve(resolution) => resolution.conflicts.view(
                        available,
                        Labels::Remote,
                        move |action| {
                            message(match action {
                                ChoiceAction::Choose(plan, index, side) => {
                                    Action::ChooseConflict(plan, index, side)
                                }
                                ChoiceAction::Visit(plan, index) => {
                                    Action::VisitConflict(plan, index)
                                }
                            })
                        },
                        context,
                    ),
                    _ => input(),
                },
            ),
        ];
        if let Some(path) = self
            .working_copy
            .as_ref()
            .filter(|_| matches!(self.mode, Mode::External | Mode::Review(_)))
        {
            fields.push(KeyedView::new(
                "working-copy",
                TextBlock::new()
                    .automation_name("VS Code working copy")
                    .is_text_selection_enabled(true)
                    .text_wrapping(TextWrapping::Wrap)
                    .text(path.to_string_lossy()),
            ));
        }
        if !self.status.is_empty() {
            fields.push(KeyedView::new(
                "status",
                TextBlock::new()
                    .automation_id("sftp-editor-status")
                    .text(&self.status)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        if let Mode::Review(review) = &self.mode
            && self.peer.is_some()
        {
            fields.push(KeyedView::new(
                "keep-deployed-copy",
                CheckBox::new()
                    .automation_name("Keep deployed version")
                    .is_checked(self.keep_deployed_copy)
                    .is_enabled(available && self.generation == generation && review.changed)
                    .on_is_checked_changed(
                        context.callback(move |keep| message(Action::KeepDeployedCopy(keep))),
                    )
                    .content("Keep deployed version"),
            ));
        }
        if self.original.is_some() && matches!(self.mode, Mode::Edit | Mode::Review(_)) {
            fields.push(KeyedView::new(
                "refresh",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        HyperlinkButton::new()
                            .automation_name("Refresh and merge…")
                            .is_enabled(
                                available
                                    && self.generation == generation
                                    && (self.input.ready() || matches!(self.mode, Mode::Review(_))),
                            )
                            .on_click(context.callback(move |_| message(Action::Refresh)))
                            .content("Refresh and merge…"),
                        if let Mode::Review(review) = &self.mode {
                            HyperlinkButton::new()
                                .automation_name("Save review locally")
                                .is_enabled(available && self.peer.is_some() && review.changed)
                                .on_click(
                                    context.callback(move |_| message(Action::SaveReviewLocally)),
                                )
                                .content("Save review locally")
                        } else {
                            View::empty()
                        },
                    )),
            ));
        }
        let filename = match &self.mode {
            Mode::Edit if self.original.is_none() => Some((&self.name, 1)),
            Mode::SaveAs(name) => Some((name, fields.len())),
            _ => None,
        };
        if let Some((name, index)) = filename {
            fields.insert(
                index,
                KeyedView::new(
                    "name",
                    TextBox::new()
                        .automation_name("New filename")
                        .automation_id("sftp-editor-filename")
                        .placeholder_text("New filename")
                        .is_enabled(!self.sftp_pending)
                        .text(name)
                        .on_text_changed(context.callback(move |name| message(Action::Name(name)))),
                ),
            );
        }
        let create = |name| {
            button(
                "Create file",
                writable && entry_path(&self.parent, name).is_ok(),
                Action::Create,
            )
        };
        let discard = || button("Discard draft…", available, Action::ConfirmDiscard);
        if matches!(self.mode, Mode::Edit) && self.original.is_some() {
            fields.push(KeyedView::new(
                "vscode",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children([
                        button("Open in VS Code", writable, Action::OpenCode),
                        button("Recover VS Code copy…", writable, Action::RecoverCode),
                    ]),
            ));
        }
        let controls = match &self.mode {
            Mode::Edit if self.original.is_none() => vec![create(&self.name), discard()],
            Mode::Edit => vec![
                button("Save", writable, Action::Save),
                button("Save as…", writable, Action::SaveAs),
                discard(),
            ],
            Mode::SaveAs(name) => vec![
                create(name),
                button("Back to editor", !self.sftp_pending, Action::Back),
            ],
            Mode::External => vec![
                button("Review saved changes", available, Action::ReviewCode),
                button("Open in VS Code", available, Action::OpenCode),
                button("Back to editor", available, Action::Back),
            ],
            Mode::Recovery { catalog, selected } => {
                let can_read = available && self.generation == generation;
                let action = selected
                    .and_then(|index| catalog.copies.get(index))
                    .map(|copy| copy.action);
                vec![
                    button(
                        if action == Some(CopyAction::Merge) {
                            "Merge copy…"
                        } else {
                            "Review copy"
                        },
                        can_read && matches!(action, Some(CopyAction::Review | CopyAction::Merge)),
                        Action::ReviewCode,
                    ),
                    button("Browse…", can_read, Action::BrowseCodeCopy),
                    button("Import local version…", can_read, Action::ImportCodeCopy),
                    button("Back to editor", available, Action::Back),
                ]
            }
            Mode::Review(review) => vec![
                button(
                    "Upload reviewed changes",
                    available && self.generation == generation && review.changed,
                    Action::UploadCode,
                ),
                button("Use in editor", available, Action::UseCodeInEditor),
                button("Back", available, Action::Back),
            ],
            Mode::Resolve(resolution) => vec![
                button(
                    "Review resolved changes",
                    available && self.generation == generation && resolution.conflicts.ready(),
                    Action::ReviewResolved,
                ),
                button("Cancel merge", available, Action::Back),
            ],
            Mode::ConfirmDiscard => {
                fields.push(KeyedView::new(
                    "confirm",
                    TextBlock::new().text("Discard this draft and its unsaved changes?"),
                ));
                vec![
                    button("Discard draft", true, Action::Discard),
                    button("Back to editor", true, Action::Back),
                ]
            }
        };
        fields.push(KeyedView::new(
            "actions",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .keyed_children(
                    controls
                        .into_iter()
                        .enumerate()
                        .map(|(i, b)| KeyedView::new(i.to_string(), b)),
                ),
        ));
        ContentDialog::new()
            .title(if self.original.is_some() {
                &self.name
            } else {
                "New text file"
            })
            .close_button_text("Close editor")
            .is_open(true)
            .on_closed(context.callback(move |_| message(Action::Close)))
            .content(
                StackPanel::new()
                    .min_width(280.0)
                    .spacing(8.0)
                    .keyed_children(fields),
            )
    }
}

impl FileDrawer {
    // The command palette only needs the current dialog identity and filename.
    // Never reconstruct the draft contents while the user types a search.
    pub(in crate::app) fn stashed_draft(&self) -> Option<(u64, &str)> {
        let editor = self.editor.as_ref().filter(|editor| !editor.is_open())?;
        Some((editor.serial, &editor.name))
    }

    // Only check on a close request or explicit draft search, never on repaint.
    // Compare the actual bytes so a round trip through the native edit control
    // does not mark a file with a BOM or mixed line endings as modified.
    pub(in crate::app) fn at_risk_draft(&self) -> Option<u64> {
        let editor = self.editor.as_ref()?;
        let at_risk = editor.sftp_pending
            || editor.work_pending.is_some()
            || editor.working_copy.is_some()
            || matches!(editor.mode, Mode::Review(_) | Mode::Resolve(_))
            || match &editor.original {
                Some(original) => editor.draft.contents() != *original,
                None => !editor.name.is_empty() || !editor.draft.contents().is_empty(),
            };
        at_risk.then_some(editor.serial)
    }

    pub(super) fn resume_draft_button(
        &self,
        pane: u64,
        context: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let serial = self.editor.as_ref()?.serial;
        Some(
            Button::new()
                .automation_name("Resume draft")
                .is_enabled(!self.entry_dialog_open())
                .on_click(
                    context.callback(move |_| {
                        Message::Files(FileAction::ResumeTextEditor(pane, serial))
                    }),
                )
                .content("Resume draft"),
        )
    }

    pub(super) fn start_editor(&mut self, serial: u64, peer: Option<BookmarkPeer>) {
        if self.editor.is_some() {
            return;
        }
        let Some((target, original, position)) = self.take_preview_for_edit(serial) else {
            return;
        };
        let (parent, name) = target.into_location();
        self.open_editor(parent, name, Some(original), peer);
        self.editor
            .as_mut()
            .expect("opened the SSH editor")
            .source_position = position;
    }

    pub(super) fn start_comparison_editor(&mut self, serial: u64, id: u64, peer: BookmarkPeer) {
        let Some(source) = self.comparison_draft(serial, id) else {
            return;
        };
        let (parent, name) = source.target.clone().into_location();
        let original = source.original.to_owned();
        let draft = TextDraft::new(source.text);
        let status = source.status();
        self.cancel_preview();
        self.open_editor_with_draft(parent, name, Some(original), draft, Some(peer));
        self.editor.as_mut().expect("opened the SSH editor").status = status;
    }

    pub(super) fn can_start_new_editor(&self, revision: u64) -> bool {
        self.open
            && self.generation != 0
            && self.listing_revision == revision
            && self.directory.is_some()
            && self.search.is_none()
            && self.bookmarks.is_none()
            && self.editor.is_none()
            && !self.busy()
    }

    pub(super) fn start_new_editor(&mut self, revision: u64) {
        if self.can_start_new_editor(revision)
            && let Some(parent) = self.directory.clone()
        {
            self.end_filter_edit();
            self.open_editor(parent, String::new(), None, None);
        }
    }

    pub(super) fn open_editor(
        &mut self,
        parent: String,
        name: String,
        original: Option<String>,
        peer: Option<BookmarkPeer>,
    ) {
        let draft = TextDraft::new(original.as_deref().unwrap_or_default());
        self.open_editor_with_draft(parent, name, original, draft, peer);
    }

    pub(super) fn open_recovered_editor(&mut self, parent: String, text: &str) {
        self.open_editor_with_draft(parent, String::new(), None, TextDraft::new(text), None);
    }

    fn open_editor_with_draft(
        &mut self,
        parent: String,
        name: String,
        original: Option<String>,
        draft: TextDraft,
        peer: Option<BookmarkPeer>,
    ) {
        self.dialog_serial = self.dialog_serial.wrapping_add(1);
        self.editor = Some(Editor {
            id: self.dialog_serial,
            serial: self.dialog_serial,
            generation: self.generation,
            parent,
            name,
            draft,
            original,
            source_position: None,
            peer,
            open: true,
            mode: Mode::Edit,
            working_copy: None,
            work_pending: None,
            sftp_pending: false,
            keep_deployed_copy: false,
            status: String::new(),
            input: DraftInput::default(),
        });
    }

    pub(super) fn resume_editor(&mut self, serial: u64) {
        if !self.open || self.entry_dialog_open() || self.picking.is_some() {
            return;
        }
        if let Some(editor) = self.editor.as_mut().filter(|e| e.serial == serial) {
            self.dialog_serial = self.dialog_serial.wrapping_add(1);
            editor.serial = self.dialog_serial;
            editor.open = true;
            self.end_filter_edit();
        }
    }

    // Explicit navigation from another tab may reopen a closed drawer. The
    // ordinary drawer callback above must still be inert once it is hidden.
    fn resume_from_window(&mut self, serial: u64) -> bool {
        if self.awaiting_native_result()
            || !self
                .editor
                .as_ref()
                .is_some_and(|editor| editor.serial == serial)
        {
            return false;
        }
        self.open = true;
        self.resume_editor(serial);
        self.cached.get_mut().take();
        true
    }

    pub(super) fn wants_deployment_record(&self, serial: u64) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| editor.serial == serial && editor.keep_deployed_copy)
    }

    pub(super) fn open_recent_ssh_editor(
        &mut self,
        parent: &str,
        name: &str,
        update: vscode::Update,
        peer: BookmarkPeer,
    ) -> bool {
        match update {
            vscode::Update::Refreshed { current, review } => {
                self.open_editor(parent.into(), name.into(), Some(current), Some(peer));
                let editor = self.editor.as_mut().expect("opened the SSH editor");
                editor.status = if review.merged && review.changed {
                    "Merged changes against the current remote file."
                } else {
                    "Reviewing the saved copy against the current remote file."
                }
                .into();
                editor.mode = Mode::Review(review);
            }
            vscode::Update::Conflicts { current, plan } => {
                self.open_editor(
                    parent.into(),
                    name.into(),
                    Some(current.clone()),
                    Some(peer),
                );
                self.editor
                    .as_mut()
                    .expect("opened the SSH editor")
                    .start_resolution(current, plan);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn editor_action(
        &mut self,
        serial: u64,
        action: Action,
    ) -> Option<(Save, Operation)> {
        let editor = self
            .editor
            .as_mut()
            .filter(|e| e.open && e.serial == serial)?;
        match action {
            Action::Close => editor.stash(),
            Action::Mounted
                if matches!(
                    editor.mode,
                    Mode::Edit | Mode::SaveAs(_) | Mode::ConfirmDiscard
                ) =>
            {
                editor.input.mounted();
            }
            Action::Mounted => {}
            _ if editor.sftp_pending || editor.work_pending.is_some() => {}
            Action::Text(text)
                if editor.input.ready()
                    && matches!(
                        editor.mode,
                        Mode::Edit | Mode::SaveAs(_) | Mode::ConfirmDiscard
                    ) =>
            {
                editor.input.edit(&mut editor.draft, text);
            }
            Action::Text(_) => {}
            Action::KeepDeployedCopy(keep) if matches!(editor.mode, Mode::Review(_)) => {
                editor.keep_deployed_copy = keep;
            }
            Action::SaveAs
                if matches!(editor.mode, Mode::Edit)
                    && editor.original.is_some()
                    && editor.generation == self.generation =>
            {
                editor.mode = Mode::SaveAs(String::new())
            }
            Action::Name(value) => match &mut editor.mode {
                Mode::Edit if editor.original.is_none() => editor.name = value,
                Mode::SaveAs(name) => *name = value,
                _ => {}
            },
            Action::SelectCodeCopy(source, index) => {
                if let Mode::Recovery { catalog, selected } = &mut editor.mode
                    && Arc::ptr_eq(catalog, &source)
                    && catalog.copies.get(index).is_some()
                    && *selected != Some(index)
                {
                    *selected = Some(index);
                    editor.status.clear();
                }
            }
            Action::ChooseConflict(plan, index, side) => {
                if let Mode::Resolve(resolution) = &mut editor.mode {
                    resolution
                        .conflicts
                        .select(ChoiceAction::Choose(plan, index, side));
                }
            }
            Action::VisitConflict(plan, index) => {
                if let Mode::Resolve(resolution) = &mut editor.mode {
                    resolution
                        .conflicts
                        .select(ChoiceAction::Visit(plan, index));
                }
            }
            Action::Back if matches!(editor.mode, Mode::Resolve(_)) => editor.leave_resolution(),
            Action::Back
                if matches!(editor.mode, Mode::Review(_)) && editor.working_copy.is_some() =>
            {
                editor.mode = Mode::External;
                editor.status.clear();
            }
            Action::Back
                if matches!(
                    editor.mode,
                    Mode::External | Mode::Recovery { .. } | Mode::Review(_)
                ) =>
            {
                editor.return_to_edit();
            }
            Action::Back => editor.mode = Mode::Edit,
            Action::UseCodeInEditor => {
                if let Mode::Review(review) = &editor.mode {
                    editor.draft = review.draft.clone();
                    editor.return_to_edit();
                }
            }
            Action::ConfirmDiscard if matches!(editor.mode, Mode::Edit) => {
                editor.mode = Mode::ConfirmDiscard
            }
            Action::Discard if matches!(editor.mode, Mode::ConfirmDiscard) => self.editor = None,
            Action::Save | Action::Create | Action::UploadCode
                if matches!(editor.mode, Mode::Review(_))
                    == matches!(action, Action::UploadCode) =>
            {
                if self.pending.is_some() || self.parsing {
                    editor.status = "Wait for the current SFTP request to finish.".into();
                } else {
                    match editor.prepare_save(self.generation, matches!(action, Action::Create)) {
                        Ok(request) => return Some(request),
                        Err(err) => editor.status = err.to_string(),
                    }
                }
            }
            Action::Discard
            | Action::ConfirmDiscard
            | Action::SaveAs
            | Action::Save
            | Action::Refresh
            | Action::Create
            | Action::UploadCode
            | Action::OpenCode
            | Action::RecoverCode
            | Action::BrowseCodeCopy
            | Action::ImportCodeCopy
            | Action::SaveReviewLocally
            | Action::KeepDeployedCopy(_)
            | Action::ReviewResolved
            | Action::ReviewCode => {}
        }
        None
    }

    pub(super) fn start_editor_work(
        &mut self,
        pane: u64,
        serial: u64,
        action: Action,
        session: &Session,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(editor) = self.editor.as_mut().filter(|editor| {
            editor.open
                && editor.serial == serial
                && !editor.sftp_pending
                && editor.work_pending.is_none()
        }) else {
            return;
        };
        let Some(original) = editor.original.as_deref() else {
            return;
        };
        let request: Box<dyn FnOnce() -> Result<vscode::Update> + Send> = match action {
            Action::UploadCode
                if editor.keep_deployed_copy && editor.generation == self.generation =>
            {
                if self.pending.is_some() || self.parsing {
                    editor.status = "Wait for the current SFTP request to finish.".into();
                    return;
                }
                let (Mode::Review(review), Some(peer)) = (&editor.mode, &editor.peer) else {
                    return;
                };
                if !review.changed {
                    return;
                }
                let recovery = editor.recovery_for(peer, original);
                let text = review.draft.contents();
                Box::new(move || {
                    recovery?
                        .prepare_deployment(&text)
                        .map(|copy| vscode::Update::DeploymentPrepared(Arc::new(copy)))
                })
            }
            Action::OpenCode if matches!(editor.mode, Mode::External) => {
                let Some(path) = editor.working_copy.clone() else {
                    return;
                };
                Box::new(move || vscode::reopen(path).map(vscode::Update::Opened))
            }
            Action::OpenCode
                if matches!(editor.mode, Mode::Edit) && editor.generation == self.generation =>
            {
                let recovery = editor.recovery(session, original);
                let text = editor.draft.contents();
                let position = editor.working_copy_position(&text);
                Box::new(move || recovery?.open(&text, position).map(vscode::Update::Opened))
            }
            Action::RecoverCode
                if matches!(editor.mode, Mode::Edit) && editor.generation == self.generation =>
            {
                if editor.draft.contents() != original {
                    editor.status =
                        "Save or discard the current editor changes before recovering a copy."
                            .into();
                    return;
                }
                let recovery = editor.recovery(session, original);
                Box::new(move || {
                    recovery?
                        .catalog()
                        .map(|list| vscode::Update::Listed(Arc::new(list)))
                })
            }
            Action::BrowseCodeCopy
                if matches!(editor.mode, Mode::Recovery { .. })
                    && editor.generation == self.generation =>
            {
                let recovery = editor.recovery(session, original);
                let owner = crate::input::window()
                    .map(|window| window.0 as usize)
                    .context("Window is not ready");
                Box::new(move || recovery?.pick(owner?))
            }
            Action::ImportCodeCopy
                if matches!(editor.mode, Mode::Recovery { .. })
                    && editor.generation == self.generation =>
            {
                let recovery = editor.recovery(session, original);
                let owner = crate::input::window()
                    .map(|window| window.0 as usize)
                    .context("Window is not ready");
                Box::new(move || {
                    let recovery = recovery?;
                    let Some(text) = vscode::pick_import_text(owner?)? else {
                        return Ok(vscode::Update::Cancelled);
                    };
                    recovery.import(&text)
                })
            }
            Action::ReviewCode if matches!(editor.mode, Mode::External) => {
                let Some(copy) = editor.working_copy.clone() else {
                    return;
                };
                // A saved copy remains reviewable after its SSH connection closes.
                let recovery = editor
                    .peer
                    .as_ref()
                    .context("The saved SSH identity is unavailable")
                    .and_then(|peer| editor.recovery_for(peer, original));
                let base = editor.draft.clone();
                Box::new(move || recovery?.review(copy, Some(base)))
            }
            Action::ReviewCode if editor.generation == self.generation => {
                let Mode::Recovery {
                    catalog,
                    selected: Some(index),
                } = &editor.mode
                else {
                    return;
                };
                let Some(copy) = catalog
                    .copies
                    .get(*index)
                    .filter(|copy| copy.action != CopyAction::Manual)
                else {
                    return;
                };
                let path = copy.path.clone();
                let recovery = editor.recovery(session, original);
                Box::new(move || recovery?.review(path, None))
            }
            Action::SaveReviewLocally => {
                let (Mode::Review(review), Some(peer)) = (&editor.mode, &editor.peer) else {
                    return;
                };
                if !review.changed {
                    return;
                }
                let recovery = editor.recovery_for(peer, original);
                let text = review.draft.contents();
                Box::new(move || {
                    recovery?
                        .save_local_copy(&text)
                        .map(vscode::Update::SavedReview)
                })
            }
            Action::ReviewResolved if editor.generation == self.generation => {
                let Mode::Resolve(resolution) = &editor.mode else {
                    return;
                };
                if !resolution.conflicts.ready() {
                    return;
                }
                let current = resolution.current.clone();
                let conflicts = resolution.conflicts.clone();
                Box::new(move || {
                    let review = vscode::Review::resolved(&current, &conflicts.render()?)?;
                    Ok(vscode::Update::Refreshed {
                        current,
                        review: Arc::new(review),
                    })
                })
            }
            _ => return,
        };
        let status = match action {
            Action::RecoverCode => "Finding saved working copies…",
            Action::BrowseCodeCopy => "Choosing a local working copy…",
            Action::ImportCodeCopy => "Importing a local version…",
            Action::SaveReviewLocally => "Saving the reviewed copy locally…",
            Action::UploadCode => "Saving a local copy before uploading…",
            Action::ReviewCode => "Reviewing saved changes…",
            Action::ReviewResolved => "Reviewing the resolved draft…",
            _ => "Opening the local working copy…",
        };
        let generation = matches!(action, Action::ReviewResolved | Action::UploadCode)
            .then_some(editor.generation);
        editor.start_work(pane, generation, status, request, context);
    }

    pub(super) fn refresh_editor(
        &mut self,
        pane: u64,
        serial: u64,
        session: &Session,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(editor) = self.editor.as_mut().filter(|editor| {
            editor.open
                && editor.serial == serial
                && !editor.sftp_pending
                && editor.work_pending.is_none()
        }) else {
            return;
        };
        if self.pending.is_some() || self.parsing {
            editor.status = "Wait for the current SFTP request to finish.".into();
            return;
        }
        let (request, operation) = match editor.prepare_refresh(self.generation) {
            Ok(prepared) => prepared,
            Err(error) => {
                editor.failed(error.to_string());
                return;
            }
        };
        if let Err(error) = self.job(
            pane,
            session,
            operation,
            Step::RefreshText(request),
            context,
        ) && let Some(editor) = &mut self.editor
        {
            editor.failed(format!("{error:#}"));
        }
    }

    pub(super) fn finish_refresh(
        &mut self,
        pane: u64,
        request: Refresh,
        result: Result<Value, String>,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(editor) = self.editor.as_mut().filter(|editor| {
            editor.id == request.id
                && editor.generation == request.generation
                && self.generation == request.generation
        }) else {
            return;
        };
        let current = match result.and_then(|reply| {
            reply["text"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| "The SFTP response was missing the refreshed text".into())
        }) {
            Ok(current) => current,
            Err(error) => {
                editor.failed(error);
                return;
            }
        };
        editor.sftp_pending = false;
        editor.start_work(
            pane,
            Some(request.generation),
            "Merging the draft…",
            move || {
                Ok(
                    match MergeCandidate::prepare(&request.original, &current, &request.draft)? {
                        MergeCandidate::Ready(review) => vscode::Update::Refreshed {
                            current,
                            review: Arc::new(review),
                        },
                        MergeCandidate::Conflicts(plan) => vscode::Update::Conflicts {
                            current,
                            plan: Arc::new(plan),
                        },
                    },
                )
            },
            context,
        );
    }

    pub(super) fn finish_editor_work(
        &mut self,
        id: u64,
        ticket: Arc<()>,
        result: Result<vscode::Update, String>,
    ) -> Option<(Save, Operation)> {
        let editor = self.editor.as_mut().filter(|editor| {
            editor.id == id
                && editor
                    .work_pending
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(&pending.ticket, &ticket))
        })?;
        let pending = editor.work_pending.take().unwrap();
        if pending
            .generation
            .is_some_and(|generation| generation != self.generation)
        {
            return None;
        }
        editor.input.invalidate();
        match result {
            Ok(vscode::Update::Opened(path)) => {
                editor.working_copy = Some(path);
                editor.mode = Mode::External;
                editor.status.clear();
            }
            Ok(vscode::Update::Listed(catalog)) => {
                if editor.open {
                    editor.mode = Mode::Recovery {
                        catalog,
                        selected: None,
                    };
                }
                editor.status.clear();
            }
            Ok(vscode::Update::Reviewed {
                copy,
                review,
                can_reopen,
            }) => {
                editor.status.clear();
                editor.working_copy = (can_reopen && !review.merged).then_some(copy);
                if editor.open {
                    if review.merged && review.changed {
                        editor.status = "Merged changes against the current remote file.".into();
                    }
                    editor.mode = Mode::Review(review);
                } else if editor.working_copy.is_some() {
                    editor.mode = Mode::External;
                }
            }
            Ok(vscode::Update::Refreshed { current, review }) => {
                editor.accept_refresh(current, review);
            }
            Ok(vscode::Update::SavedReview(path)) => {
                editor.status = format!("Saved reviewed copy to {}", path.display());
            }
            Ok(vscode::Update::DeploymentPrepared(copy)) => {
                if self.pending.is_some() || self.parsing {
                    editor.status = "The copy was saved locally. Wait for the current SFTP request before uploading.".into();
                    return None;
                }
                match editor.prepare_save(self.generation, false) {
                    Ok((mut save, operation)) => {
                        save.deployment = Some(copy);
                        return Some((save, operation));
                    }
                    Err(error) => editor.failed(format!("{error:#}")),
                }
            }
            Ok(vscode::Update::Conflicts { current, plan }) => {
                if editor.generation == self.generation {
                    editor.start_resolution(current, plan);
                }
            }
            Ok(vscode::Update::Cancelled) => editor.status.clear(),
            Err(error) => editor.status = error,
        }
        None
    }

    pub(super) fn finish_save(
        &mut self,
        save: Save,
        result: Result<Value, String>,
    ) -> Option<(String, String)> {
        let editor = self.editor.as_mut().filter(|e| e.id == save.id)?;
        let reply = match result {
            Ok(reply) => reply,
            Err(error) => {
                if !editor.open {
                    self.status = format!(
                        "Could not save {}. Resume draft to review: {error}",
                        save.name
                    );
                }
                editor.failed(error);
                return None;
            }
        };
        self.status = save.success();
        if let Some(error) = reply["deployment_record_error"].as_str() {
            self.status.push_str(&format!(
                ". The local copy was kept but could not be marked deployed. {error}"
            ));
        } else if save.deployment.is_some() {
            self.status.push_str(". Deployed version recorded.");
        }
        self.editor = None;
        (save.new_file && self.open && self.directory.as_ref() == Some(&save.parent))
            .then_some((save.parent, save.name))
    }

    pub(super) fn detach_editor(&mut self) -> Option<Editor> {
        let mut editor = self.editor.take()?;
        editor.leave_resolution();
        let tail = editor.changed_connection_message();
        editor.status = match &mut self.pending {
            Some(Pending {
                step: Step::SaveText(save),
                reply,
                ..
            }) if editor.id == save.id => match reply.try_recv() {
                Ok(Ok(_)) => format!("{} before SSH reconnected. {tail}", save.success()),
                Ok(Err(error)) => format!("{error}. {tail}"),
                Err(_) => format!("The save outcome is unknown. Check the remote file. {tail}"),
            },
            _ => tail.into(),
        };
        editor.sftp_pending = false;
        editor.stash();
        Some(editor)
    }

    pub(super) fn submit_editor_save(
        &mut self,
        pane: u64,
        session: &Session,
        save: Save,
        operation: Operation,
        context: &ComponentContext<TerminalApp>,
    ) {
        if let Err(error) = self.job(pane, session, operation, Step::SaveText(save), context)
            && let Some(editor) = &mut self.editor
        {
            editor.failed(format!("{error:#}"));
        }
    }
}

impl TerminalApp {
    pub(in crate::app) fn resume_sftp_draft(
        &mut self,
        id: TabId,
        serial: u64,
        context: &ComponentContext<Self>,
    ) {
        if !self.can_open_window_dialog()
            || self.outgoing.as_ref().is_some_and(|transfer| {
                self.tabs
                    .group_id(id)
                    .is_some_and(|group| transfer.includes_group(group))
            })
        {
            return;
        }
        let Some(AppTab {
            page: crate::app::Page::Terminal(tab),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        if !matches!(tab.source, Source::Ssh(_))
            || tab.session.frames.load().prompt.is_some()
            || tab.session.prompts.current().is_some()
            || !tab.files.resume_from_window(serial)
        {
            self.window_error = Some(
                "The draft changed or the SSH pane is busy. Check Files to resume editing.".into(),
            );
            return;
        }
        self.command_reference.close();
        self.health.close(&mut self.diagnostic_control);
        self.set_diagnostics_drawer(None);
        self.tabs.select(id);
        self.initial_grid.set(None);
        crate::input::clear_grid();
        self.sync_selection(context);
        self.activate(context);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ORIGINAL: &str = "\u{feff}first\r\nsecond\n";

    fn opened() -> (FileDrawer, u64) {
        let kind = ListedKind::Known(EntryKind::File);
        let name = "log [雪].txt";
        let mut files = FileDrawer {
            generation: 7,
            open: true,
            ..Default::default()
        };
        files.accept_listing(
            None,
            "/var/test".into(),
            vec![Entry {
                name: name.into(),
                kind,
                mtime: None,
                size: None,
            }],
        );
        files.selected = Some(name.into());
        let entry = ListedEntry {
            parent: "/var/test".into(),
            name: name.into(),
            kind,
            revision: files.listing_revision,
        };
        let (preview, _) = files
            .begin_preview(FileTarget::Listed(entry), PreviewKind::Text(None))
            .unwrap();
        files.finish_preview(preview, Ok(json!({"text":ORIGINAL})));
        files.start_editor(preview, None);
        let serial = files.editor.as_ref().unwrap().serial;
        files.editor_action(serial, Action::Mounted);
        (files, serial)
    }

    #[test]
    fn source_jump_requires_the_previewed_bytes_and_expires_on_refresh() {
        let (mut files, _) = opened();
        let editor = files.editor.as_mut().unwrap();
        assert_eq!(editor.working_copy_position(ORIGINAL), None);
        editor.source_position = Some(SourcePosition {
            line: NonZeroUsize::new(2).unwrap(),
            column: NonZeroUsize::new(6),
        });
        assert_eq!(
            editor.working_copy_position(&editor.draft.contents()),
            editor.source_position
        );
        assert_eq!(editor.working_copy_position("different\ntext"), None);
        let text = "new\nremote";
        editor.accept_refresh(
            text.into(),
            Arc::new(vscode::Review::snapshot(text, text).unwrap()),
        );
        assert_eq!(editor.working_copy_position(text), None);
    }

    #[test]
    fn new_document_requires_a_leaf_name_and_keeps_the_unsaved_draft() {
        let mut files = FileDrawer {
            generation: 7,
            open: true,
            ..Default::default()
        };
        files.accept_listing(None, "/var/test".into(), Vec::new());
        let revision = files.listing_revision;
        files.start_new_editor(revision.wrapping_sub(1));
        assert!(files.editor.is_none());

        files.start_new_editor(revision);
        let serial = files.editor.as_ref().unwrap().serial;
        files.editor_action(serial, Action::Mounted);
        assert!(files.editor_action(serial, Action::Create).is_none());
        files.editor_action(serial, Action::Name("../outside".into()));
        assert!(files.editor_action(serial, Action::Create).is_none());
        files.editor_action(serial, Action::Name("draft 雪.txt".into()));
        files.editor_action(serial, Action::Text("first\rsecond 雪".into()));
        assert!(files.editor_action(serial, Action::Save).is_none());
        let (save, operation) = files.editor_action(serial, Action::Create).unwrap();
        assert!(
            matches!(operation, Operation::SaveText { path, original: None, text }
                if path == "/var/test/draft 雪.txt" && text == "first\nsecond 雪")
        );
        files.finish_save(save, Err("An entry already exists".into()));
        assert!(
            files
                .editor
                .as_ref()
                .unwrap()
                .status
                .contains("already exists")
        );
        files.editor_action(serial, Action::Close);
        files.start_new_editor(revision);
        assert!(!files.entry_dialog_open());
        files.resume_editor(serial);
        let editor = files.editor.as_ref().unwrap();
        assert_ne!(editor.serial, serial);
        let resumed = editor.serial;
        assert_eq!(editor.name, "draft 雪.txt");
        assert_eq!(editor.draft.contents(), "first\nsecond 雪");
        files.editor_action(resumed, Action::Mounted);
        files.editor_action(resumed, Action::Name("new 雪.txt".into()));
        let (save, _) = files.editor_action(resumed, Action::Create).unwrap();
        assert_eq!(
            files.finish_save(save, Ok(json!({}))),
            Some(("/var/test".into(), "new 雪.txt".into()))
        );
        assert_eq!(files.status, "Created new 雪.txt");
        assert!(files.editor.is_none());
    }

    #[test]
    fn mounting_the_multiline_input_preserves_the_recovered_document() {
        let (mut files, previous) = opened();
        files.editor_action(previous, Action::Close);
        files.resume_editor(previous);
        let current = files.editor.as_ref().unwrap().serial;
        files.editor_action(previous, Action::Mounted);
        files.editor_action(current, Action::Text(String::new()));
        let editor = files.editor.as_ref().unwrap();
        assert!(!editor.input.ready());
        assert_eq!(editor.draft.contents(), ORIGINAL);
        files.editor_action(current, Action::Mounted);
        files.editor_action(current, Action::Text("changed\rsecond\r".into()));
        assert_eq!(
            files.editor.as_ref().unwrap().draft.contents(),
            "\u{feff}changed\r\nsecond\n"
        );
    }

    #[test]
    fn conflicts_preserve_the_draft_and_save_as_only_creates_a_sibling() {
        let (mut files, serial) = opened();
        files.editor_action(serial, Action::Text("first\rSECOND\r".into()));
        let (save, operation) = files.editor_action(serial, Action::Save).unwrap();
        let changed = "\u{feff}first\r\nSECOND\n";
        assert!(
            matches!(operation, Operation::SaveText { path, original: Some(base), text } if path == "/var/test/log [雪].txt" && base == ORIGINAL && text == changed)
        );
        files.finish_save(save, Err("The remote file changed".into()));
        let editor = files.editor.as_ref().unwrap();
        assert!(editor.open && !editor.sftp_pending);
        assert_eq!(editor.draft.contents(), changed);
        assert_eq!(editor.original.as_deref(), Some(ORIGINAL));
        files.editor_action(serial, Action::SaveAs);
        files.editor_action(serial, Action::Name("../other".into()));
        assert!(files.editor_action(serial, Action::Create).is_none());
        files.editor_action(serial, Action::Name("saved copy.txt".into()));
        let (save, operation) = files.editor_action(serial, Action::Create).unwrap();
        assert!(
            matches!(operation, Operation::SaveText { path, original: None, text } if path == "/var/test/saved copy.txt" && text == changed)
        );
        assert_eq!(
            files.finish_save(save, Ok(json!({}))),
            Some(("/var/test".into(), "saved copy.txt".into()))
        );
        assert!(files.editor.is_none());
        assert_eq!(files.status, "Created saved copy.txt");
    }

    #[test]
    fn refresh_uses_the_reviewed_snapshot_and_saves_against_the_new_baseline() -> Result<()> {
        let (mut files, serial) = opened();
        let reviewed = "\u{feff}FIRST\r\nsecond\n";
        let current = "\u{feff}first\r\nSECOND\n";
        let editor = files.editor.as_mut().unwrap();
        editor.mode = Mode::Review(Arc::new(vscode::Review::merge(
            ORIGINAL, ORIGINAL, reviewed,
        )?));
        editor.working_copy = Some(PathBuf::from("stale working copy"));
        let (request, operation) = editor.prepare_refresh(7)?;
        assert!(
            matches!(operation, Operation::PreviewText {path} if path == "/var/test/log [雪].txt")
        );
        assert_eq!(request.original, ORIGINAL);
        assert_eq!(request.draft, reviewed);

        let merge = Arc::new(vscode::Review::merge(
            &request.original,
            current,
            &request.draft,
        )?);
        editor.sftp_pending = false;
        editor.accept_refresh(current.into(), merge);
        assert!(editor.working_copy.is_none());
        let (_, operation) = files.editor_action(serial, Action::UploadCode).unwrap();
        assert!(
            matches!(operation, Operation::SaveText {original: Some(original), text, ..}
            if original == current && text == "\u{feff}FIRST\r\nSECOND\n")
        );
        Ok(())
    }

    #[test]
    fn expired_refresh_keeps_the_original_draft() -> Result<()> {
        let (mut files, _) = opened();
        let editor = files.editor.as_mut().unwrap();
        let id = editor.id;
        let ticket = Arc::new(());
        editor.work_pending = Some(EditorWork {
            ticket: ticket.clone(),
            generation: Some(7),
        });
        let latest = "new remote file";
        let update = vscode::Update::Refreshed {
            current: latest.into(),
            review: Arc::new(vscode::Review::merge(ORIGINAL, latest, ORIGINAL)?),
        };
        files.generation = 8;
        assert!(files.finish_editor_work(id, ticket, Ok(update)).is_none());
        let editor = files.editor.as_ref().unwrap();
        assert_eq!(editor.original.as_deref(), Some(ORIGINAL));
        assert_eq!(editor.draft.contents(), ORIGINAL);
        assert!(editor.work_pending.is_none());
        Ok(())
    }

    #[test]
    fn stashed_draft_tracks_only_hidden_editor_generations() {
        let (mut files, serial) = opened();
        assert_eq!(files.stashed_draft(), None);
        files.close();
        assert_eq!(files.stashed_draft(), Some((serial, "log [雪].txt")));
        assert!(files.resume_from_window(serial));
        assert_eq!(files.stashed_draft(), None);
        files.close();
        assert_ne!(files.stashed_draft().unwrap().0, serial);
        assert!(!files.resume_from_window(serial));
    }

    #[test]
    fn explicit_resume_reopens_a_hidden_draft_once_and_preserves_its_connection() {
        let (mut files, serial) = opened();
        files.editor_action(serial, Action::Text("local edit".into()));
        files.close();
        assert!(!files.resume_from_window(serial + 1));
        files.resume_editor(serial);
        assert!(!files.open);
        assert!(files.resume_from_window(serial));
        assert!(files.open && files.entry_dialog_open());
        let resumed = files.editor.as_ref().unwrap();
        assert_eq!(resumed.generation, 7);
        assert_eq!(resumed.draft.visible(), "local edit");
        assert_ne!(resumed.serial, serial);
        files.close();
        assert!(!files.resume_from_window(serial));
        assert!(!files.open);
    }

    #[test]
    fn bulk_close_only_flags_file_drafts_with_work_to_lose() {
        let (mut files, serial) = opened();
        assert_eq!(files.at_risk_draft(), None);
        files.editor_action(serial, Action::Text("changed".into()));
        assert_eq!(files.at_risk_draft(), Some(serial));
        files.close();
        assert_eq!(files.at_risk_draft(), Some(serial));
        files.open = true;
        files.resume_editor(serial);
        assert_ne!(files.at_risk_draft(), Some(serial));
        let editor = files.editor.as_mut().unwrap();
        editor.draft = TextDraft::new(ORIGINAL);
        assert_eq!(files.at_risk_draft(), None);
        files.open_editor("/tmp".into(), String::new(), None, None);
        assert_eq!(files.at_risk_draft(), None);
        files.editor.as_mut().unwrap().name = "empty.txt".into();
        assert!(files.at_risk_draft().is_some());
        files.open_recovered_editor("/tmp".into(), "recovered");
        assert!(files.at_risk_draft().is_some());
    }

    #[test]
    fn closing_and_switching_preserve_drafts_and_expire_previous_dialog_callbacks() {
        let (mut files, serial) = opened();
        files.editor_action(serial, Action::Text("unsaved".into()));
        files.close();
        assert!(!files.entry_dialog_open());
        assert!(files.editor.is_some());
        files.open = true;
        files.resume_editor(serial);
        let resumed = files.editor.as_ref().unwrap().serial;
        assert_ne!(serial, resumed);
        files.editor_action(serial, Action::Text("obsolete callback".into()));
        files.editor_action(serial, Action::Close);
        assert!(files.entry_dialog_open());
        assert_eq!(files.editor.as_ref().unwrap().draft.visible(), "unsaved");
        files.cancel_entry_dialog();
        assert!(!files.entry_dialog_open());
        files.resume_editor(resumed);
        let latest = files.editor.as_ref().unwrap().serial;
        files.editor_action(latest, Action::Discard);
        assert!(files.editor.is_some());
        files.editor_action(latest, Action::ConfirmDiscard);
        files.editor_action(latest, Action::Discard);
        assert!(files.editor.is_none());
    }

    #[test]
    fn closing_and_reconnecting_preserve_the_review_and_its_verified_destination() -> Result<()> {
        let mut files = FileDrawer {
            generation: 7,
            open: true,
            ..Default::default()
        };
        let peer: BookmarkPeer = serde_json::from_value(json!({
            "host": "original.test",
            "user": "alice",
            "port": 2222,
            "fingerprint": "SHA256:original",
        }))?;
        let reviewed = "\u{feff}reviewed first\r\nsecond\n";
        let review = Arc::new(vscode::Review::snapshot(ORIGINAL, reviewed)?);
        assert!(files.open_recent_ssh_editor(
            "/test",
            "draft.txt",
            vscode::Update::Refreshed {
                current: ORIGINAL.into(),
                review: review.clone()
            },
            peer.clone(),
        ));
        let serial = files.editor.as_ref().unwrap().serial;
        files.editor_action(serial, Action::Close);
        files.resume_editor(serial);
        let editor = files.editor.as_ref().unwrap();
        let resumed = editor.serial;
        assert!(matches!(&editor.mode, Mode::Review(current) if Arc::ptr_eq(current, &review)));

        files.observe_connection(8);
        files.resume_editor(resumed);
        let editor = files.editor.as_ref().unwrap();
        assert!(
            matches!(&editor.mode, Mode::Review(current) if current.draft.contents() == reviewed)
        );
        assert_eq!(editor.original.as_deref(), Some(ORIGINAL));
        assert_eq!(editor.peer.as_ref(), Some(&peer));
        let resumed = editor.serial;
        assert!(files.editor_action(resumed, Action::UploadCode).is_none());
        assert!(
            files
                .editor
                .as_ref()
                .unwrap()
                .status
                .contains("SSH connection changed")
        );
        Ok(())
    }

    #[test]
    fn reconnected_draft_remains_recoverable_without_writes_to_the_new_generation() {
        let (mut files, serial) = opened();
        files.editor_action(serial, Action::Text("keep this".into()));
        files.observe_connection(8);
        assert!(!files.entry_dialog_open());
        files.resume_editor(serial);
        let editor = files.editor.as_ref().unwrap();
        let serial = editor.serial;
        assert!(editor.status.contains("SSH connection changed"));
        assert_eq!(editor.draft.visible(), "keep this");
        assert!(files.editor_action(serial, Action::Save).is_none());
        files.editor_action(serial, Action::SaveAs);
        files.editor_action(serial, Action::Name("new.txt".into()));
        assert!(files.editor_action(serial, Action::Create).is_none());
        assert!(files.entry_dialog_open());
    }
}
