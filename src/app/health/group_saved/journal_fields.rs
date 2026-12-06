use super::*;
use crate::app::health::{
    journal_services::ViewState as ServiceView,
    saved_logs::{JournalDraft, JournalEdit, JournalSourceKind},
};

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

pub(super) fn service_discovery(
    state: ServiceView,
    query: &str,
    enabled: bool,
    find: impl Fn() -> Message + 'static,
    choose: impl Fn(String) -> Message + 'static,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let searching = state == ServiceView::Loading;
    let scan = match state {
        ServiceView::Idle => View::empty(),
        ServiceView::Loading => caption("Reading services from both watch windows…").into(),
        ServiceView::Ready(scan) => {
            let query = query.trim();
            let (choices, more) = scan.suggestions(query);
            let picker: View = if choices.is_empty() {
                caption(if scan.is_empty() {
                    "No service names found in the available journal entries."
                } else {
                    "No discovered services match this text."
                })
                .into()
            } else {
                let (labels, units): (Vec<_>, Vec<_>) = choices
                    .into_iter()
                    .map(|(unit, side)| (format!("{unit} · {side}"), unit.clone()))
                    .unzip();
                let selected = units.iter().position(|unit| unit == query);
                ComboBox::new()
                    .automation_name("Services found in watch windows")
                    .placeholder_text("Choose a discovered service")
                    .items_source(labels)
                    .selected_index(selected)
                    .is_enabled(enabled)
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index
                            .filter(|&index| Some(index) != selected)
                            .and_then(|index| units.get(index))
                            .cloned()
                            .map_or(Message::ControlIdle, &choose)
                    }))
                    .into()
            };
            StackPanel::new().spacing(2.0).keyed_children(
                // Replacing the filtered list also replaces its native selection.
                std::iter::once(KeyedView::new(format!("services:{query}"), picker))
                    .chain(more.then(|| {
                        KeyedView::new("limit", caption("Type to narrow the service list."))
                    }))
                    .chain(scan.notices.iter().enumerate().map(|(index, notice)| {
                        KeyedView::new(format!("notice-{index}"), caption(notice))
                    })),
            )
        }
    };
    StackPanel::new().spacing(3.0).children((
        Button::new()
            .horizontal_alignment(HorizontalAlignment::Left)
            .style(ButtonStyle::Subtle)
            .is_enabled(enabled && !searching)
            .on_click(ctx.callback(move |_| find()))
            .content("Find services in watch windows"),
        scan,
    ))
}
