//! Visit an exact line of the captured remote side without losing the diff.
use super::*;
use crate::app::text_diff::Edit;
use w11term::sftp::comparison_lines;

pub(super) struct Visit {
    comparison: Comparison,
    text_match: Option<MatchPreview>,
    find: Option<PreviewFind>,
    full_text: bool,
    formatted: bool,
    status: Option<String>,
}

impl Comparison {
    pub(super) fn source_line(&self) -> Option<NonZeroUsize> {
        let snapshots = self.reviewable()?;
        let (edit, line) = snapshots.context_change(&self.review)?;
        let text = match (&self.files, edit) {
            (ComparisonFiles::Local { .. }, Edit::Removed) => snapshots.before,
            (ComparisonFiles::Remote { .. } | ComparisonFiles::Recheck { .. }, Edit::Added) => {
                snapshots.after
            }
            _ => return None,
        };
        let line = NonZeroUsize::new(line)?;
        // File comparisons split classic Mac CR lines as well. Only offer a
        // jump when the preview's LF-based numbering denotes the same row.
        if comparison_lines(text)
            .take(line.get())
            .any(|raw| raw.ends_with('\r'))
        {
            return None;
        }
        FileTextMatch::at_line(text, line)?;
        Some(line)
    }
}

impl EntryPreview {
    pub(super) fn comparison_source_button(
        &self,
        pane: u64,
        files: &FileDrawer,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let (name, label) = if self.source_visit.is_some() {
            ("Back to comparison", "Back to diff".to_owned())
        } else if let Some(line) = self.comparison.as_ref().and_then(Comparison::source_line) {
            ("Go to source line", format!("Open line {line}"))
        } else {
            return View::empty();
        };
        let revision = self.view.revision.clone();
        let serial = self.serial;
        let generation = files.generation;
        Button::new()
            .automation_name(name)
            .padding(8.0)
            .is_enabled(files.picking.is_none() && !self.saving_snapshot)
            .on_click(context.callback(move |_| {
                Message::Files(FileAction::ComparisonSource(
                    pane,
                    generation,
                    serial,
                    revision.clone(),
                ))
            }))
            .content(label)
    }
}

impl FileDrawer {
    pub(in crate::app::file_drawer) fn toggle_comparison_source(
        &mut self,
        serial: u64,
        revision: &Arc<()>,
    ) {
        if self.picking.is_some() || self.pending.is_some() {
            return;
        }
        let Some((preview, _)) = self.ready_preview(serial) else {
            return;
        };
        if !Arc::ptr_eq(&preview.view.revision, revision) || preview.saving_snapshot {
            return;
        }
        let preview = self.preview.as_mut().unwrap();
        if let Some(visit) = preview.source_visit.take() {
            let Visit {
                mut comparison,
                text_match,
                find,
                full_text,
                formatted,
                status,
            } = *visit;
            // Retire callbacks from the old context before remounting the diff.
            self.dialog_serial = self.dialog_serial.wrapping_add(1);
            comparison.id = self.dialog_serial;
            comparison.review.renew_controls();
            preview.comparison = Some(comparison);
            preview.text_match = text_match;
            preview.find = find;
            preview.full_text = full_text;
            preview.status = status;
            preview.source_pin = None;
            if let Some(markdown) = &mut preview.markdown {
                markdown.set_shown(formatted && markdown.result.is_some());
            }
            preview.view.take();
            return;
        }
        let Some(line) = preview
            .comparison
            .as_ref()
            .and_then(Comparison::source_line)
        else {
            return;
        };
        preview.source_visit = Some(Box::new(Visit {
            comparison: preview.comparison.take().unwrap(),
            text_match: preview.text_match.take(),
            find: preview.find.take(),
            full_text: preview.full_text,
            formatted: preview.markdown.as_ref().is_some_and(|m| m.shown),
            status: preview.status.take(),
        }));
        if let Some(markdown) = &mut preview.markdown {
            markdown.set_shown(false);
        }
        preview.full_text = false;
        self.find_in_preview(serial, format!(":{line}"));
    }
}
