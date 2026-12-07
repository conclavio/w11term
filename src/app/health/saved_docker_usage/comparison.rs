use super::*;
use w11term::diagnostic_text::signed_delta;
use w11term::ssh::health::saved::docker_usage::Change;

pub(super) fn view(
    visit: &Arc<()>,
    before: &Snapshot,
    after: &Snapshot,
    query: &str,
    sort: Sort,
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
    fields.extend(controls(visit, query, sort, true, ctx));

    let terms: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
    changes.retain(|change| {
        let row = change.row();
        let name = row.name.to_lowercase();
        let former = change.before().map(|before| before.name.to_lowercase());
        terms.iter().all(|term| {
            name.contains(term)
                || row.id.contains(term)
                || former.as_ref().is_some_and(|name| name.contains(term))
        })
    });
    let magnitude = |change: &Change<'_>| change.delta(sort).map(i128::unsigned_abs);
    changes.sort_unstable_by(|left, right| {
        magnitude(right)
            .cmp(&magnitude(left))
            .then_with(|| left.row().name.cmp(&right.row().name))
            .then_with(|| left.row().id.cmp(&right.row().id))
    });
    if changes.is_empty() {
        fields.push(KeyedView::new("empty", caption("No matching containers")));
    }
    fields.extend(changes.iter().map(change_row));
    StackPanel::new().spacing(8.0).keyed_children(fields)
}

fn snapshot(label: &str, snapshot: &Snapshot) -> View {
    let scope = &snapshot.report.scope;
    let source = scope.compose_project.as_deref().map_or_else(
        || "Docker container list".into(),
        |project| {
            scope.compose_service.as_ref().map_or_else(
                || format!("Compose · {project}"),
                |service| format!("Compose · {project} / {service}"),
            )
        },
    );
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
    StackPanel::new()
        .spacing(2.0)
        .children((
            detail(
                label,
                &diagnostics::safe_text(&snapshot.path.to_string_lossy()),
            ),
            caption(&format!("{sample_label} · {}", snapshot.captured())),
            caption(&diagnostics::safe_text(&source)),
            filter,
        ))
        .into()
}

fn change_row(change: &Change<'_>) -> KeyedView {
    let row = change.row();
    let name = match change.before() {
        Some(before) if before.name != row.name => format!("{} → {}", before.name, row.name),
        _ => row.name.clone(),
    };
    let summary = match (change.before(), change.after()) {
        (Some(_), Some(_)) => format!(
            "CPU {} · Memory {} · Memory limit {}",
            format_change(change, Sort::Cpu, percentage_points),
            format_change(change, Sort::Memory, bytes),
            format_change(change, Sort::MemoryLimit, percentage_points),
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

fn percentage_points(points: u64) -> String {
    format!("{}.{:02} pp", points / 100, points % 100)
}

fn format_change(
    change: &Change<'_>,
    metric: Sort,
    magnitude: impl FnOnce(u64) -> String,
) -> String {
    change.readings(metric).map_or_else(
        || "Unavailable".into(),
        |(before, after)| signed_delta(before, after, magnitude),
    )
}
