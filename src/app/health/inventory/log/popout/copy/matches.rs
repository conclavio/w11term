//! Full, unabridged hits are an explicit copy action. A partial result never
//! reaches the system clipboard, even if selection or clipboard changes mid-read.
use super::*;
use anyhow::ensure;
use std::fmt::Write as _;

impl Filtered {
    pub(super) fn matching_text(
        &self,
        snapshot: &Snapshot,
        reference: Option<timing::Reference>,
        cancel: &TransferCancel,
    ) -> anyhow::Result<String> {
        const TOO_LARGE: &str =
            "Matching lines exceed 1 MiB. Narrow the filter or copy the current page.";
        ensure!(self.len() > 0, "No matching lines to copy");
        ensure!(self.len() - 1 <= clipboard::MAX_TEXT / 2, TOO_LARGE);
        let mut output = String::new();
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
                output.push_str("\r\n");
            }
            if let Some(reference) = reference {
                let delta = reference.difference(timing::stamp(&text));
                write!(output, "{}\t{delta}\t", snapshot.first + cursor.line + 1)?;
            }
            ensure!(
                output.len().saturating_add(text.len()) <= clipboard::MAX_TEXT,
                TOO_LARGE
            );
            output.push_str(&text);
            Ok(())
        })?;
        Ok(output)
    }
}

impl Reader {
    pub(super) fn copy_matches(&mut self, timed: bool, ctx: &ComponentContext<Self>) {
        let Some(filter) = self.page.filter.clone().filter(|f| f.query == self.query) else {
            return;
        };
        let reference = if timed {
            let Some(reference) = self.reference else {
                return;
            };
            Some(reference)
        } else {
            None
        };
        let sequence = clipboard::sequence();
        let source = self.source.clone();
        let ticket = self.prepare();
        let Some(job) = &self.pending else { return };
        let cancel = job.cancel.clone();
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
