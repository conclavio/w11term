//! Copy and save use the same complete, ordered hit list and clock. The
//! clipboard and the destination file only receive a finished result.
use super::*;
use crate::app::file_picker;
use anyhow::ensure;
use std::io;
use w11term::transcript::{self, BoundedWriter};

const FILE_LIMIT: u64 = 256 * 1024 * 1024;

impl Filtered {
    fn write_matches(
        &self,
        snapshot: &Snapshot,
        reference: Option<timing::Reference>,
        cancel: &TransferCancel,
        mut output: impl io::Write,
    ) -> anyhow::Result<()> {
        ensure!(self.len() > 0, "No matching lines to export");
        if let Some(reference) = reference {
            write!(
                output,
                "Time from line {} ({})\r\n",
                reference.line + 1,
                reference.at.to_rfc3339()
            )?;
        }
        self.visit(&snapshot.lines, 0, self.len(), cancel, |cursor, text| {
            if cursor.index > 0 {
                output.write_all(b"\r\n")?;
            }
            if let Some(reference) = reference {
                let delta = reference.difference(timing::stamp(&text));
                write!(output, "{}\t{delta}\t", snapshot.first + cursor.line + 1)?;
            }
            output.write_all(text.as_bytes())?;
            Ok(())
        })?;
        output.flush()?;
        Ok(())
    }

    pub(super) fn matching_text(
        &self,
        snapshot: &Snapshot,
        reference: Option<timing::Reference>,
        cancel: &TransferCancel,
    ) -> anyhow::Result<String> {
        const TOO_LARGE: &str =
            "Matching lines exceed 1 MiB. Save all matches from the arrow beside Copy page.";
        ensure!(
            self.len().saturating_sub(1) <= clipboard::MAX_TEXT / 2,
            TOO_LARGE
        );
        let mut bytes = Vec::new();
        let output = BoundedWriter::new(&mut bytes, clipboard::MAX_TEXT as u64, TOO_LARGE);
        self.write_matches(snapshot, reference, cancel, output)?;
        Ok(String::from_utf8(bytes)?)
    }

    pub(super) fn save_matches(
        &self,
        snapshot: &Snapshot,
        reference: Option<timing::Reference>,
        cancel: &TransferCancel,
        path: &std::path::Path,
        overwrite: bool,
    ) -> anyhow::Result<()> {
        transcript::save_with_before_publish(
            path,
            overwrite,
            |file| {
                let output = BoundedWriter::new(
                    file,
                    FILE_LIMIT,
                    "Matching lines exceed 256 MiB. Narrow the filter.",
                );
                self.write_matches(snapshot, reference, cancel, output)
                    .map_err(io::Error::other)
            },
            || {
                ensure!(!cancel.is_cancelled(), "Save canceled");
                Ok(())
            },
        )
    }
}

impl Reader {
    pub(super) fn export_matches(&mut self, name: &str, ctx: &ComponentContext<Self>) {
        let Some(filter) = self.page.filter.clone().filter(|f| f.query == self.query) else {
            return;
        };
        let reference = if matches!(name, TIMED | SAVE_TIMED) {
            let Some(reference) = self.reference else {
                return;
            };
            Some(reference)
        } else {
            None
        };
        let source = self.source.clone();
        let ticket = self.prepare();
        let Some(job) = &self.pending else { return };
        let cancel = job.cancel.clone();
        if matches!(name, SAVE | SAVE_TIMED) {
            let Some(owner) = self
                .keys
                .navigation
                .as_ref()
                .and_then(|binding| binding.hwnd())
            else {
                self.pending = None;
                self.notice = Some("The log reader window is unavailable.".into());
                return;
            };
            let owner = owner.0 as usize;
            let rejected =
                Edit::MatchesSaved(ticket.clone(), Err("File picker unavailable.".into()));
            ctx.spawn_background_with_rejection(
                move |_| {
                    let save = || -> anyhow::Result<Option<usize>> {
                        if cancel.is_cancelled() {
                            return Ok(None);
                        }
                        let Some(file) =
                            file_picker::pick(owner, file_picker::Purpose::SshLogMatches)?
                        else {
                            return Ok(None);
                        };
                        if cancel.is_cancelled() {
                            return Ok(None);
                        }
                        filter.save_matches(
                            &source.snapshot,
                            reference,
                            &cancel,
                            &file.path,
                            file.overwrite,
                        )?;
                        Ok(Some(filter.len()))
                    };
                    Edit::MatchesSaved(ticket, save().map_err(|e| format!("{e:#}")))
                },
                rejected,
            );
            return;
        }
        let sequence = clipboard::sequence();
        let rejected = Edit::MatchesReady(
            ticket.clone(),
            sequence,
            Err("Reader unavailable. Try again.".into()),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = filter
                    .matching_text(&source.snapshot, reference, &cancel)
                    .map_err(|error| format!("{error:#}"));
                Edit::MatchesReady(ticket, sequence, result)
            },
            rejected,
        );
    }
}
