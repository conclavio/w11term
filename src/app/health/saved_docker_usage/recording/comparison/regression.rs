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
        let name = match check.metric {
            Sort::Cpu => "CPU",
            Sort::Memory => "Memory used",
            Sort::MemoryLimit => "Memory limit usage",
        };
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
                caption(&format!("{} · {detail}", diagnostics::safe_text(name))).into()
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

fn amount(metric: Sort, value: u64) -> String {
    match metric {
        Sort::Memory => format!("{value} B"),
        _ => format_points(value),
    }
}
