use super::*;
use w11term::ssh::health::saved::{Outcome, docker_usage::Budget};

const TITLE: &str = "Docker peak budgets";
const SAVE: &str = "Save Docker budget report…";
const METRICS: [(Sort, &str); 3] = [
    (Sort::Cpu, "Max CPU (%)"),
    (Sort::Memory, "Max memory used (bytes)"),
    (Sort::MemoryLimit, "Max memory limit usage (%)"),
];

#[derive(Default)]
pub(super) struct Draft {
    pub expanded: bool,
    pub limits: [String; METRICS.len()],
}

impl Draft {
    pub(super) fn budgets(&self) -> Result<Vec<Budget>, String> {
        METRICS
            .iter()
            .zip(&self.limits)
            .filter_map(|(&(metric, label), text)| {
                let text = text.trim();
                if text.is_empty() {
                    return None;
                }
                Some(Budget::parse(metric, text).ok_or_else(|| {
                    let expected = match metric {
                        Sort::Memory => "a nonnegative whole number of bytes",
                        _ => "a nonnegative percentage with up to two decimal places",
                    };
                    format!("Enter {expected} for {label}.")
                }))
            })
            .collect()
    }

    pub(super) fn view(
        &self,
        browser: &Browser,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let visit = browser.visit.clone();
        let body = if self.expanded {
            let fields = METRICS.iter().enumerate().map(|(index, &(_, label))| {
                let visit = browser.visit.clone();
                KeyedView::new(
                    label,
                    Grid::new()
                        .columns([GridLength::Star(1.0), GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            caption(label).vertical_alignment(VerticalAlignment::Center),
                            TextBox::new()
                                .grid_column(1)
                                .width(104.0)
                                .automation_name(label)
                                .text(&self.limits[index])
                                .on_text_changed(ctx.callback(move |value| {
                                    edit(&visit, Edit::BudgetLimit(index, value))
                                })),
                        )),
                )
            });
            StackPanel::new()
                .spacing(6.0)
                .keyed_children(fields.chain(std::iter::once(KeyedView::new(
                    "result",
                    self.result(browser, export_idle, ctx),
                ))))
        } else {
            View::empty()
        };
        Expander::new()
            .automation_name(TITLE)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.expanded)
            .on_is_expanded_changed(
                ctx.callback(move |expanded| edit(&visit, Edit::BudgetExpanded(expanded))),
            )
            .slots([
                SlotView::new(ExpanderSlot::Header, caption(TITLE)),
                SlotView::new(ExpanderSlot::Content, body),
            ])
    }

    fn result(&self, browser: &Browser, export_idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let limits = match self.budgets() {
            Ok(budgets) if budgets.is_empty() => {
                return caption("Enter at least one limit.").into();
            }
            Ok(budgets) => budgets,
            Err(error) => return caption(&error).into(),
        };
        let report =
            match browser
                .recording
                .check_peaks(browser.source_path(), &browser.query, &limits)
            {
                Ok(report) => report,
                Err(error) => return caption(&diagnostics::safe_text(&error.to_string())).into(),
            };
        let status = match report.outcome {
            Outcome::Passed => "Docker budgets passed",
            Outcome::Exceeded => "Docker budget exceeded",
            Outcome::Inconclusive => "Docker budget inconclusive",
        };
        let mut fields = vec![KeyedView::new("status", TextBlock::new().text(status))];
        if report.selected_containers == 0 {
            fields.push(KeyedView::new(
                "empty",
                caption("No containers match the filter."),
            ));
        }
        for check in &report.checks {
            if check.containers.is_empty() {
                continue;
            }
            let label = match check.metric {
                Sort::Cpu => "CPU",
                Sort::Memory => "Memory used",
                Sort::MemoryLimit => "Memory limit usage",
            };
            let breaches = check
                .containers
                .iter()
                .filter(|row| row.outcome == Outcome::Exceeded)
                .count();
            let missing = check
                .containers
                .iter()
                .filter(|row| row.measured_samples < row.present_samples)
                .count();
            let peak = check
                .containers
                .first()
                .and_then(|row| row.peak.as_ref().map(|peak| (row, peak)));
            let evidence = match peak {
                Some((row, peak)) => {
                    let visit = browser.visit.clone();
                    let id = row.id.to_owned();
                    let offset = peak.offset_seconds;
                    let name = diagnostics::safe_text(row.name);
                    let open = format!("Open {label} peak sample");
                    Grid::new()
                        .columns([GridLength::Star(1.0), GridLength::Auto])
                        .column_spacing(6.0)
                        .children((
                            StackPanel::new().spacing(2.0).children((
                                caption(&format!(
                                    "{name} · Peak {} · +{offset} s",
                                    amount(check.metric, peak.value)
                                )),
                                caption(&local_time(peak.sampled_at)),
                            )),
                            Button::new()
                                .grid_column(1)
                                .style(ButtonStyle::Subtle)
                                .automation_name(&open)
                                .on_click(ctx.callback(move |_| {
                                    edit(&visit, Edit::Jump(offset, id.clone()))
                                }))
                                .content("Open sample"),
                        ))
                }
                None => caption("Peak unavailable").into(),
            };
            fields.push(KeyedView::new(
                label,
                StackPanel::new().spacing(2.0).children((
                    caption(&format!(
                        "{label} · {} · Limit {}",
                        check.outcome.label(),
                        amount(check.metric, check.maximum)
                    )),
                    caption(&format!(
                        "{breaches} over limit · {missing} with missing readings"
                    )),
                    evidence,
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
                .on_click(ctx.callback(move |_| edit(&visit, Edit::SaveBudget)))
                .content(SAVE),
        ));
        StackPanel::new().spacing(6.0).keyed_children(fields)
    }
}

fn amount(metric: Sort, value: u64) -> String {
    match metric {
        Sort::Memory => format!("{value} B"),
        _ => format_percent(value),
    }
}
