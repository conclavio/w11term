use super::*;
use w11term::ssh::health::saved::Outcome;

const SAVE: &str = "Save Docker regression verdict…";

pub(super) fn view(
    browser: &Browser,
    comparison: RecordingComparison<'_>,
    export_idle: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let visit = browser.visit.clone();
    browser.budget.panel(
        budget::Kind::Increase,
        move |change| message(Action::Budget(visit.clone(), change)),
        || result(browser, comparison, export_idle, ctx),
        ctx,
    )
}

fn result(
    browser: &Browser,
    comparison: RecordingComparison<'_>,
    export_idle: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let limits = match browser.budget.budgets(budget::Kind::Increase) {
        Ok(budgets) if budgets.is_empty() => return caption("Enter at least one limit.").into(),
        Ok(budgets) => budgets,
        Err(error) => return caption(&error).into(),
    };
    let report = match comparison.check_increases(&limits) {
        Ok(report) => report,
        Err(error) => return caption(&diagnostics::safe_text(&error.to_string())).into(),
    };
    let status = match report.outcome {
        Outcome::Passed => "Docker regression budgets passed",
        Outcome::Exceeded => "Docker regression budget exceeded",
        Outcome::Inconclusive => "Docker regression budget inconclusive",
    };
    let mut fields = vec![KeyedView::new("status", TextBlock::new().text(status))];
    if report.comparison.containers.is_empty() {
        fields.push(KeyedView::new("empty", caption("No matching containers")));
    }
    for check in &report.checks {
        if check.containers.is_empty() {
            continue;
        }
        let name = metric_label(check.metric);
        let breached = check
            .containers
            .iter()
            .filter(|row| row.outcome == Outcome::Exceeded)
            .count();
        let inconclusive = check
            .containers
            .iter()
            .filter(|row| row.outcome == Outcome::Inconclusive)
            .count();
        let example = check
            .containers
            .iter()
            .zip(&report.comparison.containers)
            .filter(|(row, _)| row.outcome == check.outcome)
            .max_by_key(|(row, _)| row.observed_increase)
            .map_or_else(View::empty, |(row, compared)| {
                let name = compared
                    .after
                    .as_ref()
                    .or(compared.before.as_ref())
                    .map_or("", |side| side.name);
                let detail = row.reason.map_or_else(
                    || {
                        row.observed_increase.map_or_else(String::new, |increase| {
                            format!("Observed increase {}", amount(check.metric, increase))
                        })
                    },
                    |reason| reason.label().into(),
                );
                let name = diagnostics::safe_text(name);
                StackPanel::new().spacing(2.0).children((
                    caption(&format!("{name} · {detail}")),
                    peak_samples(browser, compared, check.metric, &name, ctx),
                ))
            });
        fields.push(KeyedView::new(
            name,
            StackPanel::new().spacing(2.0).children((
                caption(&format!(
                    "{name} · {} · Limit {}",
                    check.outcome.label(),
                    amount(check.metric, check.maximum)
                )),
                caption(&format!(
                    "{breached} over limit · {inconclusive} inconclusive"
                )),
                example,
            )),
        ));
    }
    let visit = browser.visit.clone();
    fields.push(KeyedView::new(
        "save",
        Button::new()
            .automation_name(SAVE)
            .horizontal_alignment(HorizontalAlignment::Left)
            .is_enabled(export_idle)
            .on_click(ctx.callback(move |_| message(Action::SaveBudget(visit.clone()))))
            .content(SAVE),
    ));
    StackPanel::new().spacing(6.0).keyed_children(fields)
}

fn peak_samples(
    browser: &Browser,
    row: &RecordingComparisonRow<'_>,
    metric: Sort,
    name: &str,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let index = Sort::OPTIONS
        .iter()
        .position(|(sort, _)| *sort == metric)
        .expect("recordings summarize each Docker usage metric");
    let readings = &row.metrics[index];
    let metric_name = metric_label(metric);
    let side = |index: usize, side: &'static str, button| {
        let container = [row.before.as_ref(), row.after.as_ref()][index];
        let reading = [readings.before.as_ref(), readings.after.as_ref()][index];
        let Some((container, peak)) =
            container.zip(reading.and_then(|reading| reading.peak.as_ref()))
        else {
            return View::empty();
        };
        let detail = peak_detail(metric, peak.value, peak.offset_seconds, peak.sampled_at);
        usage_row_actions(
            caption(&format!("{side} observed peak {detail}")).into(),
            browser.sample_button(
                button,
                format!("Open {side} {metric_name} peak for {name}"),
                (index, peak.offset_seconds, container.id),
                ctx,
            ),
        )
    };
    StackPanel::new().spacing(2.0).children((
        side(0, "Before", "Open Before"),
        side(1, "After", "Open After"),
    ))
}

fn metric_label(metric: Sort) -> &'static str {
    match metric {
        Sort::Cpu => "CPU",
        Sort::Memory => "Memory used",
        Sort::MemoryLimit => "Memory limit usage",
    }
}

fn amount(metric: Sort, value: u64) -> String {
    match metric {
        Sort::Memory => format!("{value} B"),
        _ => format_points(value),
    }
}
