use super::*;
use crate::app::text_diff::write_file_changes;
use std::io::{BufWriter, Write};

pub(super) struct Report {
    remote: String,
    origin: Option<Arc<str>>,
    selected_label: String,
    selected: Arc<LocalReview>,
    reference: Reference,
}

enum Reference {
    Original,
    Saved(Arc<LocalComparison>),
    Live(Arc<live::Snapshot>),
}

impl Report {
    pub(super) fn capture(local: &LocalCopies, path: &Path) -> Option<Self> {
        let selected = local.selected.as_ref().filter(|selected| {
            selected.path == path && selected.merge.is_none() && !selected.is_editing()
        })?;
        let review = selected.review.clone()?;
        let reference = match &selected.comparison {
            Some(Comparison::Saved(copy)) => Reference::Saved(copy.snapshot.clone()?),
            Some(Comparison::Live(current)) => Reference::Live(current.clone()?),
            None => {
                review.original_text()?;
                Reference::Original
            }
        };
        Some(Self {
            remote: local.remote.clone(),
            origin: local.origin.clone(),
            selected_label: selected.label.clone(),
            selected: review,
            reference,
        })
    }

    pub(super) fn save(&self, owner: usize) -> Result<Option<PathBuf>> {
        let Some(file) = file_picker::pick(owner, file_picker::Purpose::SaveEditorComparison)?
        else {
            return Ok(None);
        };
        w11term::sftp::export_editor_file(&file.path, |output| self.write(output))?;
        Ok(Some(file.path))
    }

    fn write(&self, output: &mut std::fs::File) -> Result<()> {
        let mut output = BufWriter::new(output);
        writeln!(output, "SFTP comparison\r\nFile: {:?}\r", self.remote)?;
        if let Some(origin) = &self.origin {
            writeln!(output, "SSH destination: {origin:?}\r")?;
        }
        let selected = format!("Saved version: {}", self.selected_label);
        let (before, after, removed, added) = match &self.reference {
            Reference::Original => (
                self.selected
                    .original_text()
                    .context("The saved original is unavailable")?,
                self.selected.text.as_str(),
                if self.selected.uses_rollback_baseline() {
                    ROLLBACK_BASELINE
                } else {
                    ORIGINAL_BASELINE
                }
                .to_owned(),
                selected,
            ),
            Reference::Saved(copy) => (
                copy.baseline_text(),
                self.selected.text.as_str(),
                format!("Saved version: {}", copy.baseline.label),
                selected,
            ),
            Reference::Live(current) => (
                self.selected.text.as_str(),
                current.current.as_str(),
                selected,
                "SSH file captured for the comparison".into(),
            ),
        };
        writeln!(
            output,
            "Removed lines: {removed:?}\r\nAdded lines: {added:?}\r"
        )?;
        if let Reference::Live(current) = &self.reference
            && let Some(entry) = current.matched_version()
        {
            writeln!(output, "Matching deployment: {:?}\r", entry.label)?;
        }
        writeln!(output, "\r")?;
        write_file_changes(&mut output, before, after)?;
        output.flush()?;
        Ok(())
    }
}
