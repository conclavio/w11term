use super::*;
use w11term::ssh::{TriageBatchOutcome, TriageBatchStatus};

pub(super) fn fields(
    batch: &Arc<TriageBatch>,
    idle: bool,
    ctx: &ViewContext<TerminalApp>,
) -> Vec<KeyedView> {
    let targets = batch.targets();
    let collected = targets
        .iter()
        .filter(|row| matches!(row.status, TriageBatchStatus::Collected { .. }))
        .count();
    let status = match batch.outcome() {
        TriageBatchOutcome::Complete => "Complete",
        TriageBatchOutcome::Partial => "Partial",
        TriageBatchOutcome::Failed => "Failed",
    };
    let mut fields = vec![detail(
        "batch-summary",
        format!(
            "{status} · {collected} of {} reports collected",
            targets.len()
        ),
    )];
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
                    .into()
            }
            TriageBatchStatus::Failed { error } => StackPanel::new()
                .spacing(2.0)
                .children((
                    heading,
                    TextBlock::new().text("Failed"),
                    TextBlock::new()
                        .text(display_output(error))
                        .text_wrapping(TextWrapping::Wrap),
                ))
                .into(),
        };
        fields.push(KeyedView::new(
            format!("batch-target-{}", row.pane),
            row_view,
        ));
    }
    fields
}

impl Panel {
    pub(super) fn load_batch(&mut self, batch: Arc<TriageBatch>) {
        self.activity = None;
        self.last_path = Some(batch.path().to_owned());
        self.batch_return = None;
        self.repeat = None;
        self.comparison = None;
        self.profile_source = None;
        self.busy_processes.clear();
        self.status = Some("Opened Linux triage batch".into());
        self.content = Some(Content::Batch(batch));
    }

    pub(super) fn open_batch_report(
        &mut self,
        batch: Arc<TriageBatch>,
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
