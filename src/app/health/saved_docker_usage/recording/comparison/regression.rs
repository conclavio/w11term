use super::*;
use w11term::ssh::health::{
    log_snapshot::DockerBudgetVerdict,
    saved::{
        Outcome,
        docker_usage::{PeakRegressionReason, PeakRegressionReport},
    },
};

const SAVE: &str = "Save Docker regression verdict…";

#[derive(Clone, PartialEq, Eq)]
struct PeakSample {
    id: String,
    sampled_at: String,
    offset: u64,
    value: u64,
}

struct Example<'a> {
    name: &'a str,
    metric: Sort,
    maximum: u64,
    outcome: Outcome,
    increase: Option<u64>,
    reason: Option<PeakRegressionReason>,
    samples: [Option<PeakSample>; 2],
}

struct PeakWitness {
    query: String,
    match_names: bool,
    metric: Sort,
    maximum: u64,
    outcome: Outcome,
    samples: [PeakSample; 2],
}

pub struct EvidenceRequest {
    source: Connection,
    evidence: Evidence,
    witness: Arc<PeakWitness>,
}

pub(super) fn view(
    browser: &Browser,
    comparison: RecordingComparison<'_>,
    app: &TerminalApp,
    export_idle: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let visit = browser.visit.clone();
    browser.budget.panel(
        budget::Kind::Increase,
        move |change| message(Action::Budget(visit.clone(), change)),
        || result(browser, comparison, app, export_idle, ctx),
        ctx,
    )
}

fn result(
    browser: &Browser,
    comparison: RecordingComparison<'_>,
    app: &TerminalApp,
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
    let source = matching_connection(&browser.loaded.recordings[0], app);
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
        let example = example(&report, check.metric).map_or_else(View::empty, |example| {
            example.view(browser, source, export_idle, ctx)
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

fn example<'a>(report: &PeakRegressionReport<'a>, metric: Sort) -> Option<Example<'a>> {
    let check = report.checks.iter().find(|check| check.metric == metric)?;
    let (result, compared) = check
        .containers
        .iter()
        .zip(&report.comparison.containers)
        .filter(|(row, _)| row.outcome == check.outcome)
        .max_by_key(|(row, _)| row.observed_increase)?;
    let index = Sort::OPTIONS
        .iter()
        .position(|(sort, _)| *sort == metric)
        .expect("recordings summarize each Docker usage metric");
    let containers = [compared.before.as_ref(), compared.after.as_ref()];
    let readings = &compared.metrics[index];
    let samples = [readings.before.as_ref(), readings.after.as_ref()];
    Some(Example {
        name: containers[1].or(containers[0]).map_or("", |side| side.name),
        metric,
        maximum: check.maximum,
        outcome: check.outcome,
        increase: result.observed_increase,
        reason: result.reason,
        samples: [0, 1].map(|side| {
            let peak = samples[side]?.peak.as_ref()?;
            Some(PeakSample {
                id: containers[side]?.id.into(),
                sampled_at: peak.sampled_at.into(),
                offset: peak.offset_seconds,
                value: peak.value,
            })
        }),
    })
}

impl Example<'_> {
    fn view(
        &self,
        browser: &Browser,
        source: Option<Connection>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let name = diagnostics::safe_text(self.name);
        let detail = self.reason.map_or_else(
            || {
                self.increase.map_or_else(String::new, |increase| {
                    format!("Observed increase {}", amount(self.metric, increase))
                })
            },
            |reason| reason.label().into(),
        );
        let metric_name = metric_label(self.metric);
        let side = |index: usize, side: &'static str, button| {
            let Some(sample) = &self.samples[index] else {
                return View::empty();
            };
            let detail = peak_detail(self.metric, sample.value, sample.offset, &sample.sampled_at);
            usage_row_actions(
                caption(&format!("{side} observed peak {detail}")).into(),
                browser.sample_button(
                    button,
                    format!("Open {side} {metric_name} peak for {name}"),
                    (index, sample.offset, &sample.id),
                    ctx,
                ),
            )
        };
        StackPanel::new().spacing(2.0).children((
            caption(&format!("{name} · {detail}")),
            side(0, "Before", "Open Before"),
            side(1, "After", "Open After"),
            self.actions(browser, source, export_idle, ctx),
        ))
    }

    fn actions(
        &self,
        browser: &Browser,
        source: Option<Connection>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let [Some(before), Some(after)] = &self.samples else {
            return View::empty();
        };
        let samples = [before.clone(), after.clone()];
        if capture_samples(&browser.loaded, &samples, self.metric).is_none() {
            return View::empty();
        }
        let witness = Arc::new(PeakWitness {
            query: browser.query.clone(),
            match_names: browser.match_names,
            metric: self.metric,
            maximum: self.maximum,
            outcome: self.outcome,
            samples,
        });
        let metric = metric_label(self.metric);
        let button = |evidence, label, action| {
            let visit = browser.visit.clone();
            let witness = Arc::clone(&witness);
            Button::new()
                .style(ButtonStyle::Subtle)
                .automation_name(format!("Compare {metric} peak {action}"))
                .is_enabled(source.is_some() && export_idle)
                .on_click(ctx.callback(move |_| {
                    source.map_or(Message::ControlIdle, |source| {
                        message(Action::ComparePeakEvidence(
                            visit.clone(),
                            EvidenceRequest {
                                source,
                                evidence,
                                witness: Arc::clone(&witness),
                            },
                        ))
                    })
                }))
                .content(label)
        };
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .children((
                button(Evidence::Logs, "Compare peak logs", "logs"),
                button(Evidence::Events, "Compare peak events", "events"),
            ))
    }
}

fn capture_samples(
    loaded: &Loaded,
    samples: &[PeakSample; 2],
    metric: Sort,
) -> Option<[EvidenceSample; 2]> {
    let [before, after] = [0, 1].map(|side| {
        let sample = &samples[side];
        let point = trend::point_at(loaded.recordings[side].slots(), sample.offset, &sample.id);
        if point.sampled_at() != Some(sample.sampled_at.as_str())
            || point.value(metric) != Some(sample.value)
        {
            return None;
        }
        EvidenceSample::for_point(
            &loaded.paths[side],
            &point,
            DockerSampleKind::ObservedPeak,
            metric,
        )
    });
    Some([before?, after?])
}

impl TerminalApp {
    pub(super) fn compare_docker_peak_evidence(
        &mut self,
        visit: &Arc<()>,
        request: EvidenceRequest,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(browser) = self.docker_evidence_browser(visit, request.source) else {
            return;
        };
        let witness = &request.witness;
        if browser.trend.is_some()
            || !browser.budget.expanded
            || browser.query != witness.query
            || browser.match_names != witness.match_names
        {
            return;
        }
        let Some(example) = current_example(browser, witness.metric) else {
            return;
        };
        if example.maximum != witness.maximum
            || example.outcome != witness.outcome
            || !example
                .samples
                .iter()
                .zip(&witness.samples)
                .all(|(current, shown)| current.as_ref() == Some(shown))
        {
            return;
        }
        let Some([mut before, mut after]) =
            capture_samples(&browser.loaded, &witness.samples, witness.metric)
        else {
            return;
        };
        let Some(observed_increase) = example.increase else {
            return;
        };
        if DockerSampleContext::attach_peak_verdict(
            [
                (&before.id, &mut before.sample),
                (&after.id, &mut after.sample),
            ],
            DockerBudgetVerdict {
                maximum: example.maximum,
                outcome: example.outcome,
                observed_increase,
                reason: example.reason,
            },
        )
        .is_err()
        {
            return;
        }
        let origin = match request.evidence {
            Evidence::Logs => Origin::DockerPeakLogs,
            Evidence::Events => Origin::DockerPeakEvents,
        };
        self.compare_docker_evidence(
            request.source,
            [before, after],
            request.evidence,
            origin,
            ctx,
        );
    }
}

fn current_example(browser: &Browser, metric: Sort) -> Option<Example<'_>> {
    let limits = browser.budget.budgets(budget::Kind::Increase).ok()?;
    let comparison = browser.loaded.report(browser.options()).ok()?;
    let report = comparison.check_increases(&limits).ok()?;
    example(&report, metric)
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
