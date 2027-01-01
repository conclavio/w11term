use super::*;
use tokio::sync::mpsc;
use w11term::session::{FolderComparisonSide, compare_remote_folder_sides};
use w11term::sftp::ComparedRemoteContent;

pub struct WindowFolderReference {
    pub(in crate::app) id: u64,
    pub(super) inventory: Arc<FolderInventory>,
    pub(super) peer: BookmarkPeer,
    input: mpsc::WeakUnboundedSender<Command>,
    pub(super) generation: u64,
    pub(super) changed: watch::Receiver<()>,
}

impl WindowFolderReference {
    pub(in crate::app::file_drawer) fn root(&self) -> &str {
        &self.inventory.root
    }

    pub(super) fn live_input(&self) -> Option<mpsc::UnboundedSender<Command>> {
        if !matches!(self.changed.has_changed(), Ok(false)) {
            return None;
        }
        self.input.upgrade().filter(|input| !input.is_closed())
    }

    pub(in crate::app::file_drawer) fn label(&self) -> String {
        format!(
            "Window folder reference  {} · {}",
            self.peer.destination_label(),
            self.inventory.root
        )
    }
}

pub(super) struct WindowComparison {
    pub(super) reference: Arc<WindowFolderReference>,
    pub(super) current: BookmarkPeer,
}

impl WindowComparison {
    pub(super) fn reference_is_live(&self) -> bool {
        self.reference.live_input().is_some()
    }
}

#[derive(Clone)]
pub enum Action {
    Pin {
        revision: u64,
        expected: Weak<FolderInventory>,
    },
    Compare {
        revision: u64,
        expected: Weak<WindowFolderReference>,
    },
    Clear(Weak<WindowFolderReference>),
}

impl FileDrawer {
    pub(in crate::app::file_drawer) fn pinnable_folder_reference(
        &self,
    ) -> Option<&Arc<FolderInventory>> {
        self.folder_reference.as_ref().filter(|reference| {
            reference.origin == FolderOrigin::Remote && reference.saved_source.is_none()
        })
    }

    pub(in crate::app::file_drawer) fn pin_window_folder_reference(
        &self,
        session: &Session,
        revision: u64,
        expected: &Weak<FolderInventory>,
    ) -> Option<Arc<WindowFolderReference>> {
        if !self.can_report_folder(revision) {
            return None;
        }
        let inventory = self.pinnable_folder_reference()?;
        if Arc::as_ptr(inventory) != expected.as_ptr() {
            return None;
        }
        let changed = session.ssh_connection_changes();
        let live = session.ssh_connection_at(self.generation)?;
        Some(Arc::new(WindowFolderReference {
            id: next_comparison_id(),
            inventory: inventory.clone(),
            peer: BookmarkPeer::from_connection(&live),
            input: session.input.downgrade(),
            generation: self.generation,
            changed,
        }))
    }

    pub(in crate::app::file_drawer) fn start_window_folder_comparison(
        &mut self,
        revision: u64,
        reference: Arc<WindowFolderReference>,
        session: &Session,
    ) -> Option<(u64, Operation)> {
        if !self.can_report_folder(revision) {
            return None;
        }
        let live = session.ssh_connection_at(self.generation)?;
        let directory = self.directory.clone()?;
        let inventory = reference.inventory.clone();
        let serial = self.begin_folder_report(Kind::Comparison, directory.clone());
        self.folder_report.as_mut()?.window = Some(WindowComparison {
            reference,
            current: BookmarkPeer::from_connection(&live),
        });
        Some((
            serial,
            Operation::InventoryFolder {
                path: directory,
                reference: Some(inventory),
            },
        ))
    }

    pub(super) fn read_window_folder_pair(
        &mut self,
        pane: u64,
        session: &Session,
        serial: u64,
        operation: Operation,
        step: Step,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        let window = self
            .folder_report
            .as_ref()
            .filter(|panel| panel.serial == serial)
            .and_then(|panel| panel.window.as_ref())
            .context("The window folder comparison has closed")?;
        let (relative, current_root, mode) = match operation {
            Operation::VerifyComparedFile {
                relative,
                current_root,
                ..
            } => (relative, current_root, ComparedRemoteContent::Sha256),
            Operation::ReadComparedFolderText {
                relative,
                current_root,
                ..
            } => (relative, current_root, ComparedRemoteContent::Text),
            _ => bail!("Choose a file contents comparison"),
        };
        let reference = window.reference.live_input()
            .context("The reference SSH connection ended. Pin a new folder reference to compare file contents")?;
        let current = session
            .ssh_connection_at(self.generation)
            .context("The current SSH connection ended")?;
        ensure!(
            BookmarkPeer::from_connection(&current) == window.current,
            "The current SSH destination changed"
        );
        let cancel = self
            .comparison_verification_cancel()
            .context("The comparison has closed")?;
        let reply = compare_remote_folder_sides(
            FolderComparisonSide {
                input: &reference,
                generation: window.reference.generation,
                root: window.reference.inventory.root.clone(),
            },
            FolderComparisonSide {
                input: &session.input,
                generation: self.generation,
                root: current_root,
            },
            relative,
            mode,
            cancel,
        )?;
        self.pending = Some(Pending::new(pane, step, reply, None, None, context)?);
        Ok(())
    }
}
