use super::*;
use chrono::{DateTime, Local};
use w11term::sftp::{FolderReferenceSource, open_folder_reference, write_folder_reference};

#[derive(Clone)]
pub enum Action {
    Choose {
        revision: u64,
        save: bool,
    },
    ChooseDigests {
        revision: u64,
        expected: Weak<FolderInventory>,
    },
    Finished(u64, Result<Option<Outcome>, String>),
}

#[derive(Clone)]
pub enum Outcome {
    Saved(PathBuf),
    Loaded(Arc<FolderInventory>),
}

pub(in crate::app::file_drawer) fn label(
    origin: FolderOrigin,
    source: Option<&FolderReferenceSource>,
    root: &str,
    report: bool,
) -> String {
    let kind = if source.is_some() {
        "Saved folder reference"
    } else {
        reference_label(origin, report)
    };
    format!("{kind}  {root}")
}

pub(super) fn provenance(origin: FolderOrigin, source: &FolderReferenceSource) -> String {
    let destination = match origin {
        FolderOrigin::Remote => source.endpoint.as_deref().unwrap_or("SSH"),
        FolderOrigin::Windows => "Windows",
    };
    let time = i64::try_from(source.saved_unix_seconds)
        .ok()
        .and_then(|seconds| DateTime::from_timestamp(seconds, 0))
        .map(|time| {
            time.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S %:z")
                .to_string()
        });
    match time {
        Some(time) => format!("{destination} · Saved {time}"),
        None => destination.to_owned(),
    }
}

impl FileDrawer {
    pub(in crate::app::file_drawer) fn pick_folder_reference_archive(
        &mut self,
        pane: u64,
        session: &Session,
        revision: u64,
        save: bool,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        if !self.can_report_folder(revision) {
            return Ok(());
        }
        let reference = if save {
            let Some(inventory) = self.folder_reference.clone() else {
                return Ok(());
            };
            let endpoint =
                if inventory.origin == FolderOrigin::Remote && inventory.saved_source.is_none() {
                    let connection = session
                        .ssh_connection_at(self.generation)
                        .context("The SSH destination is unavailable")?;
                    Some(BookmarkPeer::from_connection(&connection).destination_label())
                } else {
                    None
                };
            Some((inventory, endpoint))
        } else {
            None
        };
        self.launch_folder_reference_picker(pane, reference, context)
    }

    pub(super) fn launch_folder_reference_picker(
        &mut self,
        pane: u64,
        reference: Option<(Arc<FolderInventory>, Option<String>)>,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        let save = reference.is_some();
        let owner = crate::input::window()
            .map(|window| window.0 as usize)
            .context("The window is unavailable")?;
        let serial = self.start_picker();
        let generation = self.generation;
        let ready = move |result| {
            Message::Files(FileAction::FolderReferenceArchive(
                pane,
                generation,
                Action::Finished(serial, result),
            ))
        };
        context.spawn_background_with_rejection(
            move |_| {
                let purpose = file_picker::Purpose::FolderReferenceArchive { save };
                let result = if let Some((inventory, endpoint)) = reference {
                    comparison_export::save_as(owner, purpose, |file| {
                        write_folder_reference(file, &inventory, endpoint)
                    })
                    .map(|path| path.map(Outcome::Saved))
                } else {
                    file_picker::pick(owner, purpose).and_then(|file| {
                        file.map(|file| {
                            open_folder_reference(&file.path)
                                .map(Arc::new)
                                .map(Outcome::Loaded)
                        })
                        .transpose()
                    })
                };
                ready(result.map_err(|error| format!("{error:#}")))
            },
            ready(Err("The folder reference worker is unavailable.".into())),
        );
        Ok(())
    }

    pub(in crate::app::file_drawer) fn finish_folder_reference_archive(
        &mut self,
        serial: u64,
        result: Result<Option<Outcome>, String>,
    ) {
        if !self.finish_picker(serial) {
            return;
        }
        match result {
            Ok(Some(Outcome::Saved(path))) => {
                if self
                    .folder_report
                    .as_ref()
                    .is_some_and(|panel| panel.digest_archive.is_some())
                {
                    self.cancel_folder_report();
                }
                self.status = format!("Saved folder reference to {}", path.display());
            }
            Ok(Some(Outcome::Loaded(inventory))) => {
                self.status = format!(
                    "Loaded saved folder reference · {} entries",
                    inventory.entries.len()
                );
                self.folder_reference = Some(inventory);
            }
            Ok(None) => {}
            Err(error) => {
                let error = format!("Could not open or save the folder reference. {error}");
                if let Some(capture) = self
                    .folder_report
                    .as_mut()
                    .and_then(|panel| panel.digest_archive.as_mut())
                {
                    capture.save_failed(error);
                } else {
                    self.status = error;
                }
            }
        }
    }
}
