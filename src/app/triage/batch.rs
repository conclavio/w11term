use super::*;
use w11term::ssh::{TriageBatchOutcome, TriageBatchStatus, TriageBatchTarget};

pub(super) const COMPARED_BATCHES: &str = "Compared Linux triage batches";

mod hosts;
pub use hosts::BatchView;

pub(super) fn fields(
    batch: &Arc<BatchView>,
    idle: bool,
    can_review: bool,
    width: f64,
    ctx: &ViewContext<TerminalApp>,
) -> Vec<KeyedView> {
    let targets = batch.source.targets();
    let collected = targets
        .iter()
        .filter(|row| matches!(row.status, TriageBatchStatus::Collected { .. }))
        .count();
    let status = match batch.source.outcome() {
        TriageBatchOutcome::Complete => "Complete",
        TriageBatchOutcome::Partial => "Partial",
        TriageBatchOutcome::Failed => "Failed",
    };
    let before = batch.source.clone();
    let page = batch.clone();
    let mut fields = vec![
        detail(
            "batch-summary",
            format!(
                "{status} · {collected} of {} reports collected",
                targets.len()
            ),
        ),
        KeyedView::new(
            "compare-batch",
            StackPanel::new()
                .orientation(if width >= 390.0 {
                    Orientation::Horizontal
                } else {
                    Orientation::Vertical
                })
                .spacing(8.0)
                .children((
                    Button::new()
                        .is_enabled(idle && collected > 0)
                        .on_click(
                            ctx.callback(move |_| message(Action::ToggleHostMetrics(page.clone()))),
                        )
                        .content(if batch.expanded() {
                            "Hide host metrics"
                        } else {
                            "Show host metrics"
                        }),
                    Button::new()
                        .is_enabled(idle)
                        .on_click(
                            ctx.callback(move |_| message(Action::CompareBatch(before.clone()))),
                        )
                        .content("Compare with batch…"),
                )),
        ),
    ];
    batch.append_metrics(&mut fields, idle, can_review, width, ctx);
    for (index, row) in targets.iter().enumerate() {
        let heading = TextBlock::new()
            .text(row.endpoint.clone())
            .font_size(14.0)
            .text_wrapping(TextWrapping::Wrap);
        let row_view: View = match &row.status {
            TriageBatchStatus::Collected { .. } => {
                let batch = batch.clone();
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        StackPanel::new()
                            .spacing(2.0)
                            .children((heading, TextBlock::new().text("Collected"))),
                        Button::new()
                            .grid_column(1)
                            .vertical_alignment(VerticalAlignment::Center)
                            .automation_name(format!("Open report for {}", row.endpoint))
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| {
                                message(Action::OpenBatchReport(batch.clone(), index))
                            }))
                            .content("Open report"),
                    ))
            }
            TriageBatchStatus::Failed { error } => StackPanel::new().spacing(2.0).children((
                heading,
                TextBlock::new().text("Failed"),
                TextBlock::new()
                    .text(display_output(error))
                    .text_wrapping(TextWrapping::Wrap),
            )),
        };
        fields.push(KeyedView::new(
            format!("batch-target-{}", row.pane),
            row_view,
        ));
    }
    fields
}

pub(super) fn comparison_fields(
    comparison: &Arc<TriageBatchComparison>,
    verdict: Option<&Arc<batch_budget::Verdict>>,
    idle: bool,
    ctx: &ViewContext<TerminalApp>,
) -> Vec<KeyedView> {
    let [before, after] = comparison.paths();
    let mut fields = vec![KeyedView::new(
        "batch-sources",
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                StackPanel::new().spacing(4.0).keyed_children([
                    detail(
                        "batch-before",
                        display_output(&format!("Before · {}", before.display())),
                    ),
                    detail(
                        "batch-after",
                        display_output(&format!("After · {}", after.display())),
                    ),
                ]),
                Border::new()
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Top)
                    .content(batch_budget::menu(comparison, verdict, idle, ctx)),
            )),
    )];
    if let Some(verdict) = verdict {
        fields.extend(verdict.summary());
    }
    for (index, row) in comparison.rows().iter().enumerate() {
        let endpoint = row.endpoint();
        let open = if comparison.has_report_pair(index) {
            let comparison = comparison.clone();
            Button::new()
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .automation_name(format!("Compare reports for {endpoint}"))
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| {
                    message(Action::CompareBatchReports(comparison.clone(), index))
                }))
                .content("Compare reports")
        } else {
            View::empty()
        };
        let before = side("Before", comparison.side(index, 0));
        let after = side("After", comparison.side(index, 1));
        let budget = verdict.map_or_else(View::empty, |verdict| verdict.row_view(index));
        fields.push(KeyedView::new(
            format!("compare-batch-target-{index}"),
            StackPanel::new().spacing(3.0).children((
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        TextBlock::new()
                            .text(endpoint)
                            .font_size(14.0)
                            .text_wrapping(TextWrapping::Wrap),
                        open,
                    )),
                Grid::new()
                    .columns([GridLength::STAR, GridLength::STAR])
                    .column_spacing(8.0)
                    .children((before, Border::new().grid_column(1).content(after))),
                budget,
            )),
        ));
    }
    fields
}

fn side(label: &str, target: Option<&TriageBatchTarget>) -> View {
    let (status, error) = match target.map(|target| &target.status) {
        Some(TriageBatchStatus::Collected { .. }) => ("Collected", None),
        Some(TriageBatchStatus::Failed { error }) => ("Failed", Some(error.as_str())),
        None => ("Absent", None),
    };
    StackPanel::new().spacing(2.0).keyed_children(
        std::iter::once(detail("status", format!("{label} · {status}")))
            .chain(error.map(|error| detail("failure", display_output(error)))),
    )
}

pub(super) enum Pair {
    ChooseAfter {
        before: Arc<TriageBatch>,
        owner: usize,
    },
    Saved([PathBuf; 2]),
}

impl Panel {
    pub(super) fn load_batch(&mut self, batch: Arc<TriageBatch>) {
        self.restore_batch(BatchView::new(batch));
    }

    pub(super) fn restore_batch(&mut self, batch: Arc<BatchView>) {
        self.activity = None;
        self.last_path = Some(batch.source.path().to_owned());
        self.batch_return = None;
        self.repeat = None;
        self.comparison = None;
        self.profile_source = None;
        self.busy_processes.clear();
        self.status = Some("Opened Linux triage batch".into());
        self.content = Some(Content::Batch(batch));
    }

    pub(super) fn load_batch_comparison(&mut self, comparison: Arc<TriageBatchComparison>) {
        self.load_batch(comparison.before().clone());
        self.status = Some(COMPARED_BATCHES.into());
        self.content = Some(Content::BatchComparison {
            model: comparison,
            verdict: None,
        });
    }

    pub(in crate::app) fn compare_saved_batches(
        &mut self,
        paths: [PathBuf; 2],
        ctx: &ComponentContext<TerminalApp>,
    ) -> bool {
        if self.pending.is_some() {
            return false;
        }
        self.compare_batch(Pair::Saved(paths), ctx);
        true
    }

    pub(super) fn compare_batch(&mut self, pair: Pair, ctx: &ComponentContext<TerminalApp>) {
        let ticket = self.begin(match pair {
            Pair::ChooseAfter { .. } => "Choosing the After Linux triage batch…",
            Pair::Saved(_) => "Comparing saved Linux triage batches…",
        });
        let rejected = message(Action::Finished(
            ticket.clone(),
            Err("Triage batch comparison worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let (before, after) = match pair {
                        Pair::ChooseAfter { before, owner } => {
                            let purpose =
                                file_picker::Purpose::CompareTriageBatch(before.path().to_owned());
                            let Some(selected) = file_picker::pick(owner, purpose)? else {
                                return Ok(None);
                            };
                            (before, selected.path)
                        }
                        Pair::Saved([path, after]) => {
                            let before = TriageBatch::load(&path).with_context(|| {
                                format!("Opening Before batch {}", path.display())
                            })?;
                            (Arc::new(before), after)
                        }
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let after = Arc::new(
                        TriageBatch::load(&after)
                            .with_context(|| format!("Opening After batch {}", after.display()))?,
                    );
                    let comparison = TriageBatchComparison::new(before, after)?;
                    Ok(Some(Outcome::ComparedBatches(Arc::new(comparison))))
                })()
                .map_err(|error| format!("{error:#}"));
                message(Action::Finished(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn compare_batch_reports(
        &mut self,
        comparison: Arc<TriageBatchComparison>,
        index: usize,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let Some(Content::BatchComparison { verdict, .. }) = &self.content else {
            return;
        };
        let verdict = verdict.clone();
        let ticket = self.begin("Comparing the selected host reports…");
        let rejected = message(Action::Finished(
            ticket.clone(),
            Err("Triage comparison reader unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    comparison
                        .load_reports(index)
                        .and_then(|(reports, paths)| {
                            let mut view =
                                compare::Comparison::new(reports.map(Arc::new), paths.map(Some));
                            if let Some(verdict) = verdict {
                                verdict.apply_to_host(index, &mut view)?;
                            }
                            Ok(Some(Outcome::ComparedBatchReports {
                                comparison: Box::new(view),
                                endpoint: comparison.rows()[index].endpoint().to_owned(),
                            }))
                        })
                        .map_err(|error| format!("{error:#}"))
                };
                message(Action::Finished(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn open_batch_report(
        &mut self,
        batch: Arc<BatchView>,
        index: usize,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let ticket = self.begin("Opening Linux triage report…");
        let rejected = message(Action::Finished(
            ticket.clone(),
            Err("Triage report reader unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    batch
                        .source
                        .load_report(index)
                        .map(move |(report, path)| {
                            Some(Outcome::OpenedBatchReport {
                                batch,
                                report: Arc::new(report),
                                path,
                            })
                        })
                        .map_err(|error| format!("{error:#}"))
                };
                message(Action::Finished(ticket, result))
            },
            rejected,
        );
    }
}
