//! Snapshot local edits at the click. No capture, SSH command or staged
//! attachment is consulted by the file writer.
use super::*;
use std::io::{self, Write};

pub(super) enum Snapshot {
    Results(Vec<String>),
    Differences(String),
    Excerpt(String),
}

impl State {
    pub(super) fn can_save_text(&self) -> bool {
        if self.busy() || self.removal().is_some() || self.finder.is_some() {
            return false;
        }
        match &self.comparison {
            Some(preview) => preview.export_text().is_some(),
            None => self.results.selected_edits().is_some(),
        }
    }

    pub(super) fn save_snapshot(&self, version: &Arc<()>) -> Option<Snapshot> {
        if !Arc::ptr_eq(&self.revision, version) || !self.can_save_text() {
            return None;
        }
        // An incomplete filter must never fall back to all selected results.
        Some(match &self.comparison {
            Some(preview) => Snapshot::Differences(preview.export_text()?.to_owned()),
            None => Snapshot::Results(
                self.results
                    .selected_edits()?
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            ),
        })
    }
}

impl Snapshot {
    pub(super) fn subject(&self) -> text_export::Subject {
        match self {
            Self::Results(_) => text_export::Subject::ScratchpadResults,
            Self::Differences(_) => text_export::Subject::ScratchpadDifferences,
            Self::Excerpt(_) => text_export::Subject::ScratchpadExcerpt,
        }
    }

    pub(super) fn write_to(&self, file: &mut impl Write) -> io::Result<()> {
        match self {
            Self::Differences(text) | Self::Excerpt(text) => file.write_all(text.as_bytes()),
            Self::Results(rows) => {
                // Use the same visible text as a full attachment. Normalize one
                // result at a time off the UI thread, without a model input cap.
                for (i, row) in rows.iter().enumerate() {
                    if i != 0 {
                        file.write_all(results::SEPARATOR.as_bytes())?;
                    }
                    file.write_all(results::visible(row).as_bytes())?;
                }
                Ok(())
            }
        }
    }
}
