use super::*;
use w11term::ssh::health::saved::docker_usage::{Change, format_points};

const EXPORT: &str = "Export comparison as Markdown…";
const CHANGES_ONLY: &str = "Changes only";

pub(super) fn view(
    visit: &Arc<()>,
    before: &Snapshot,
    after: &Snapshot,
    selection: Selection<'_>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let mut changes = match before.report.compare(&after.report) {
        Ok(changes) => changes,
        Err(error) => return caption(&diagnostics::safe_text(&error.to_string())).into(),
    };
    let endpoint = &before.report.endpoint;
    let before_only = changes
        .iter()
        .filter(|change| change.after().is_none())
        .count();
    let after_only = changes
        .iter()
        .filter(|change| change.before().is_none())
        .count();
    let matched = changes.len() - before_only - after_only;
    let mut fields = vec![
        KeyedView::new(
            "endpoint",
            caption(&diagnostics::safe_text(&diagnostics::ssh_endpoint(
                &endpoint.user,
                &endpoint.host,
                endpoint.port,
            ))),
        ),
        KeyedView::new("before", snapshot("Before", before)),
        KeyedView::new("after", snapshot("After", after)),
        KeyedView::new(
            "counts",
            caption(&format!(
                "{matched} in both · {before_only} Before only · {after_only} After only"
            )),
        ),
    ];
    if before.report.scope != after.report.scope {
        fields.push(KeyedView::new(
            "scope-difference",
            caption("Capture scopes differ"),
        ));
    }
    fields.extend(controls(visit, selection.query, selection.sort, true, ctx));
    let toggle = visit.clone();
    let export = visit.clone();
    fields.push(KeyedView::new(
        "comparison-actions",
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(8.0)
            .children((
                CheckBox::new()
                    .automation_name(CHANGES_ONLY)
                    .is_checked(selection.changes_only)
                    .on_is_checked_changed(ctx.callback(move |enabled| {
                        message(Action::ChangesOnly(toggle.clone(), enabled))
                    }))
                    .content(CHANGES_ONLY),
                Button::new()
                    .automation_name(EXPORT)
                    .on_click(
                        ctx.callback(move |_| message(Action::ExportMarkdown(export.clone()))),
                    )
                    .content(EXPORT),
            )),
    ));
    selection.apply(&mut changes);
    if changes.is_empty() {
        let empty = if selection.changes_only {
            "No matching changes"
        } else {
            "No matching containers"
        };
        fields.push(KeyedView::new("empty", caption(empty)));
    }
    fields.extend(changes.iter().map(change_row));
    StackPanel::new().spacing(8.0).keyed_children(fields)
}

fn snapshot(label: &str, snapshot: &Snapshot) -> View {
    let scope = &snapshot.report.scope;
    let filter: View = if scope.filter.is_empty() {
        View::empty()
    } else {
        caption(&format!(
            "Capture filter · {}",
            diagnostics::safe_text(&scope.filter)
        ))
        .into()
    };
    let sample_label = if snapshot.report.stale {
        "Stale sample"
    } else {
        "Sampled"
    };
    StackPanel::new().spacing(2.0).children((
        detail(
            label,
            &diagnostics::safe_text(&snapshot.path.to_string_lossy()),
        ),
        caption(&format!("{sample_label} · {}", snapshot.captured())),
        caption(&diagnostics::safe_text(&scope.label())),
        filter,
    ))
}

fn change_row(change: &Change<'_>) -> KeyedView {
    let row = change.row();
    let name = change.display_name();
    let summary = match (change.before(), change.after()) {
        (Some(_), Some(_)) => format!(
            "CPU {} · Memory {} · Memory limit {}",
            change.format_delta(Sort::Cpu, format_points),
            change.format_delta(Sort::Memory, bytes),
            change.format_delta(Sort::MemoryLimit, format_points),
        ),
        (Some(_), None) => "Only in Before snapshot".into(),
        _ => "Only in After snapshot".into(),
    };
    KeyedView::new(
        row.id.as_str(),
        StackPanel::new().spacing(2.0).children((
            detail(&diagnostics::safe_text(&name), &summary),
            caption(&format!("ID {}", row.id)).is_text_selection_enabled(true),
            reading("Before", change.before()),
            reading("After", change.after()),
        )),
    )
}

fn reading(label: &str, row: Option<&Row>) -> View {
    row.map_or_else(View::empty, |row| {
        caption(&format!("{label} · {}", usage_summary(row))).into()
    })
}
