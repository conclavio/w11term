//! Pin one remote file, then review an explicit copy into another open folder.
//! The pin owns neither an SSH channel nor file contents.
use super::*;
use tokio::sync::mpsc;
use w11term::{
    diagnostic_text::approval_text,
    session::{FolderComparisonSide, copy_missing_folder_file},
    sftp::{FolderEntry, MISSING_FILE_MAX_BYTES, valid_folder_comparison_root},
};

#[derive(Clone)]
pub enum Action {
    Pin(FileTarget),
    Review {
        revision: u64,
        expected: Weak<SourceFile>,
    },
    Finish(u64, ContentDialogResult),
    Clear(Weak<SourceFile>),
    Stop(u64),
}

pub struct SourceFile {
    pane: u64,
    generation: u64,
    input: mpsc::WeakUnboundedSender<Command>,
    changed: watch::Receiver<()>,
    peer: BookmarkPeer,
    root: String,
    name: String,
    entry: FolderEntry,
}

impl SourceFile {
    fn sender(&self) -> Option<mpsc::UnboundedSender<Command>> {
        if !matches!(self.changed.has_changed(), Ok(false)) {
            return None;
        }
        self.input.upgrade().filter(|sender| !sender.is_closed())
    }

    fn path(&self) -> String {
        format!("{}/{}", self.root.trim_end_matches('/'), self.name)
    }

    pub(super) fn label_for(&self, pane: u64) -> Option<String> {
        (self.pane == pane).then(|| format!("Pinned for copy · {}", approval_text(&self.path())))
    }

    pub(super) fn matches_hit(&self, pane: u64, hit: &FilenameMatch) -> bool {
        self.pane == pane
            && self.root == hit.parent
            && self.name == hit.name
            && self.entry.size == hit.size
            && self.entry.mtime == hit.mtime
    }
}

impl TerminalApp {
    pub(super) fn current_file_pin(&self) -> Option<&Arc<SourceFile>> {
        let source = self.pinned_file.as_ref()?;
        let Page::Terminal(tab) = &self.tabs.get(self.tab_for_pane(source.pane)?)?.page else {
            return None;
        };
        (source.sender()?.same_channel(&tab.session.input)
            && tab.session.ssh_connection_generation() == Some(source.generation))
        .then_some(source)
    }
}

pub(super) struct Review {
    pub(super) serial: u64,
    revision: u64,
    source: Arc<SourceFile>,
    destination: BookmarkPeer,
    directory: String,
}

impl Review {
    pub(super) fn dialog(
        &self,
        pane: u64,
        generation: u64,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let serial = self.serial;
        let text = |label: String| {
            TextBlock::new()
                .text(approval_text(&label))
                .text_wrapping(TextWrapping::Wrap)
        };
        ContentDialog::new()
            .title("Copy pinned file")
            .primary_button_text("Copy file")
            .close_button_text("Cancel")
            .is_open(true)
            .on_closed(ctx.callback(move |result| {
                Message::Files(FileAction::PinnedCopy(pane, generation, Action::Finish(serial, result)))
            }))
            .content(ScrollViewer::new().max_height(350.).content(
                StackPanel::new().spacing(10.).min_width(300.).children((
                    text(format!("From  {} · {}", self.source.peer.destination_label(), self.source.path())),
                    text(format!("To  {} · {}/{}", self.destination.destination_label(), self.directory.trim_end_matches('/'), self.source.name)),
                    text(format!("{} bytes", self.source.entry.size.unwrap_or_default())),
                    text("Read the current file over SFTP through this PC and create a private copy. Copy stops if the destination name already exists.".into()),
                )),
            ))
    }
}

pub(super) struct Running {
    pub(super) serial: u64,
    pub(super) cancel: TransferCancel,
}

impl Drop for Running {
    fn drop(&mut self) {
        // A closed destination or failed timer must release any in-flight relay.
        self.cancel.cancel();
    }
}

fn measurement(
    parent: &str,
    name: &str,
    size: Option<u64>,
    mtime: Option<u32>,
) -> Option<FolderEntry> {
    if !valid_folder_comparison_root(parent) {
        return None;
    }
    entry_path(parent, name).ok()?;
    let mut measured = FolderEntry::measured_file(size.filter(|&n| n <= MISSING_FILE_MAX_BYTES)?);
    measured.mtime = mtime;
    Some(measured)
}

pub(super) fn measure_hit(hit: &FilenameMatch) -> Option<FolderEntry> {
    if hit.kind != Some(EntryKind::File) {
        return None;
    }
    measurement(&hit.parent, &hit.name, hit.size, hit.mtime)
}

impl FileDrawer {
    fn pin_entry(&self, target: &ListedEntry) -> Option<FolderEntry> {
        if !self.can_report_folder(target.revision)
            || target.kind != ListedKind::Known(EntryKind::File)
            || self.check_selected(target).is_err()
        {
            return None;
        }
        let entry = self.page_entries().find(|e| e.name == target.name)?;
        measurement(&target.parent, &target.name, entry.size, entry.mtime)
    }

    pub(super) fn can_pin_file(&self, target: &ListedEntry) -> bool {
        self.pin_entry(target).is_some()
    }

    pub(super) fn pinned_copy_action(
        &mut self,
        session: &Session,
        pin: &mut Option<Arc<SourceFile>>,
        action: Action,
        ctx: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        match action {
            Action::Pin(target) => {
                let entry = match &target {
                    FileTarget::Listed(entry) => self.pin_entry(entry),
                    FileTarget::Search(serial, hit) => self.pin_search_entry(*serial, hit),
                }
                .context("Select a current regular file up to 32 MiB")?;
                let (root, name) = target.into_location();
                let changed = session.ssh_connection_changes();
                let live = session
                    .ssh_connection_at(self.generation)
                    .context("Source SSH connection ended")?;
                let source = SourceFile {
                    pane: session.pane_id,
                    generation: self.generation,
                    input: session.input.downgrade(),
                    changed,
                    peer: BookmarkPeer::from_connection(&live),
                    root,
                    name,
                    entry,
                };
                if self.search.is_none() {
                    self.status.clear();
                }
                *pin = Some(Arc::new(source));
            }
            Action::Clear(expected) => {
                if !self.busy()
                    && pin
                        .as_ref()
                        .is_some_and(|p| Arc::as_ptr(p) == expected.as_ptr())
                {
                    *pin = None;
                    if self.search.is_none() {
                        self.status = "File pin cleared".into();
                    }
                }
            }
            Action::Review { revision, expected } => {
                ensure!(
                    self.can_report_folder(revision),
                    "The destination listing changed. Reopen the folder menu."
                );
                let source = pin
                    .as_ref()
                    .filter(|p| Arc::as_ptr(p) == expected.as_ptr())
                    .context("The pinned file changed. Choose it again.")?;
                let directory = self
                    .directory
                    .clone()
                    .filter(|dir| valid_folder_comparison_root(dir))
                    .context("Open an absolute destination folder first")?;
                let path = entry_path(&directory, &source.name)?;
                let live = session
                    .ssh_connection_at(self.generation)
                    .context("Destination SSH connection ended")?;
                let destination = BookmarkPeer::from_connection(&live);
                ensure!(
                    destination != source.peer || path != source.path(),
                    "Choose a different destination folder"
                );
                self.end_filter_edit();
                self.dialog_serial = self.dialog_serial.wrapping_add(1);
                self.copy_review = Some(Review {
                    serial: self.dialog_serial,
                    revision,
                    source: source.clone(),
                    destination,
                    directory,
                });
            }
            Action::Finish(serial, result) => {
                if self.copy_review.as_ref().is_none_or(|r| r.serial != serial) {
                    return Ok(());
                }
                let review = self.copy_review.take().unwrap();
                if result != ContentDialogResult::Primary {
                    return Ok(());
                }
                self.start_pinned_copy(session, pin.as_ref(), review, ctx)?;
            }
            Action::Stop(serial) => {
                if let Some(Step::PinnedCopy(job)) = self.pending.as_ref().map(|p| &p.step)
                    && job.serial == serial
                {
                    job.cancel.cancel();
                    self.status = "Stopping copy…".into();
                }
            }
        }
        Ok(())
    }

    fn start_pinned_copy(
        &mut self,
        session: &Session,
        pin: Option<&Arc<SourceFile>>,
        review: Review,
        ctx: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        let source = &review.source;
        ensure!(
            pin.is_some_and(|p| Arc::ptr_eq(p, source)),
            "Pin the source file again. The original selection expired."
        );
        ensure!(
            self.can_report_folder(review.revision)
                && self.directory.as_ref() == Some(&review.directory),
            "The destination folder changed. Review it again."
        );
        let input = source
            .sender()
            .context("The source SSH session ended. Pin the file again.")?;
        let live = session
            .ssh_connection_at(self.generation)
            .context("The destination SSH session ended")?;
        ensure!(
            BookmarkPeer::from_connection(&live) == review.destination,
            "The destination SSH identity changed"
        );
        let job = Running {
            serial: review.serial,
            cancel: TransferCancel::default(),
        };
        let reply = copy_missing_folder_file(
            FolderComparisonSide {
                input: &input,
                generation: source.generation,
                root: source.root.clone(),
            },
            FolderComparisonSide {
                input: &session.input,
                generation: self.generation,
                root: review.directory,
            },
            source.name.clone(),
            source.entry,
            vec![],
            source.changed.clone(),
            job.cancel.clone(),
        )?;
        self.pending = Some(Pending::new(
            session.pane_id,
            Step::PinnedCopy(job),
            reply,
            None,
            None,
            ctx,
        )?);
        self.status = format!("Copying {} through SFTP…", approval_text(&source.name));
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn selected(name: &str, kind: ListedKind) -> (FileDrawer, ListedEntry) {
        let target = ListedEntry {
            name: name.into(),
            parent: "/from".into(),
            kind,
            revision: 2,
        };
        (
            FileDrawer {
                open: true,
                generation: 1,
                listing_revision: 2,
                directory: Some(target.parent.clone()),
                selected: Some(target.name.clone()),
                entries: vec![Entry {
                    name: target.name.clone(),
                    kind,
                    size: Some(MISSING_FILE_MAX_BYTES),
                    mtime: Some(17),
                }],
                ..Default::default()
            },
            target,
        )
    }

    #[test]
    fn pins_only_the_current_selection_with_its_measured_metadata() {
        let (mut drawer, target) = selected("two words", ListedKind::Known(EntryKind::File));
        let expected = drawer.pin_entry(&target).unwrap();
        assert_eq!(expected.size, Some(MISSING_FILE_MAX_BYTES));
        assert_eq!(expected.mtime, Some(17));
        drawer.listing_revision += 1;
        assert!(!drawer.can_pin_file(&target));
        drawer.listing_revision = target.revision;
        drawer.selected = None;
        assert!(!drawer.can_pin_file(&target));
        drawer.selected = Some(target.name.clone());
        drawer.entries[0].size = None;
        assert!(!drawer.can_pin_file(&target));
        drawer.entries[0].size = Some(MISSING_FILE_MAX_BYTES + 1);
        assert!(!drawer.can_pin_file(&target));
    }

    #[test]
    fn a_pin_requires_a_single_safe_regular_file() {
        for name in ["..", "sub/entry", "other\\entry", "bad\nname"] {
            let (drawer, target) = selected(name, ListedKind::Known(EntryKind::File));
            assert!(!drawer.can_pin_file(&target));
        }
        for kind in [
            ListedKind::Missing,
            ListedKind::Unsupported,
            ListedKind::Known(EntryKind::Directory),
        ] {
            let (drawer, target) = selected("other", kind);
            assert!(!drawer.can_pin_file(&target));
        }
    }

    #[test]
    fn dropping_a_pending_copy_signals_the_relay() {
        let cancel = TransferCancel::default();
        let running = Running {
            serial: 1,
            cancel: cancel.clone(),
        };
        assert!(!cancel.is_cancelled());
        drop(running);
        assert!(cancel.is_cancelled());
    }
}
