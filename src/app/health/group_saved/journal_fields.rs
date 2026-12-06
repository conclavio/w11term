use super::*;
use crate::app::health::saved_logs::{JournalDraft, JournalEdit, JournalSourceKind};

pub(super) struct Names {
    pub(super) source: &'static str,
    pub(super) severity: &'static str,
    pub(super) unit: &'static str,
}

pub(super) fn controls(
    draft: &JournalDraft,
    names: Names,
    service_extras: View,
    enabled: bool,
    edit: impl Fn(JournalEdit) -> Message + Clone + 'static,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let unit_edit = edit.clone();
    let service = if draft.source == JournalSourceKind::Service {
        StackPanel::new().spacing(2.0).children((
            TextBox::new()
                .automation_name(names.unit)
                .placeholder_text("Service unit, e.g. worker.service")
                .text(&draft.unit)
                .is_enabled(enabled)
                .on_text_changed(ctx.callback(move |unit| unit_edit(JournalEdit::Unit(unit)))),
            service_extras,
            if !draft.valid() && !draft.unit.trim().is_empty() {
                caption("Enter an exact systemd service instance.").into()
            } else {
                View::empty()
            },
        ))
    } else {
        View::empty()
    };
    let source_edit = edit.clone();
    StackPanel::new().spacing(4.0).children((
        Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
            .column_spacing(8.0)
            .children((
                ComboBox::new()
                    .automation_name(names.source)
                    .items_source(JournalSourceKind::OPTIONS.map(JournalSourceKind::label))
                    .selected_index(
                        JournalSourceKind::OPTIONS
                            .iter()
                            .position(|source| *source == draft.source),
                    )
                    .is_enabled(enabled)
                    .on_selection_changed(
                        ctx.callback(move |index| source_edit(JournalEdit::Source(index))),
                    ),
                journal_severity_combo(draft.severity)
                    .grid_column(1)
                    .automation_name(names.severity)
                    .is_enabled(enabled)
                    .on_selection_changed(
                        ctx.callback(move |index| edit(JournalEdit::Severity(index))),
                    ),
            )),
        service,
    ))
}
