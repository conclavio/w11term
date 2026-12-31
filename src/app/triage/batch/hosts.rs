//! Compare peers within a single saved batch. Values and drill-down share
//! the same validated report even when a file is moved after expansion.
use super::*;
use w11term::diagnostic_text::approval_text_preview;
use w11term::ssh::TriageMetric;
use w11term::triage_comparison::{compact_local_window, coverage_summary, hosts as peers};

enum Host {
    Collected(Arc<TriageReport>, PathBuf),
    Unavailable(String),
    Failed,
}

pub struct BatchView {
    pub(in crate::app::triage) source: Arc<TriageBatch>,
    pub(in crate::app::triage) summary: Option<String>,
    hosts: Option<Vec<Host>>,
}

impl BatchView {
    pub(in crate::app::triage) fn new(source: Arc<TriageBatch>) -> Arc<Self> {
        Arc::new(Self {
            source,
            summary: None,
            hosts: None,
        })
    }

    pub(in crate::app::triage) fn expanded(&self) -> bool {
        self.hosts.is_some()
    }

    pub(in crate::app::triage) fn report(
        &self,
        index: usize,
    ) -> Option<(Arc<TriageReport>, PathBuf)> {
        match self.hosts.as_ref()?.get(index)? {
            Host::Collected(report, path) => Some((report.clone(), path.clone())),
            _ => None,
        }
    }

    fn read(source: Arc<TriageBatch>, cancelled: impl Fn() -> bool) -> Option<Arc<Self>> {
        let mut hosts = Vec::new();
        for (index, target) in source.targets().iter().enumerate() {
            if cancelled() {
                return None;
            }
            hosts.push(match target.status {
                TriageBatchStatus::Failed { .. } => Host::Failed,
                TriageBatchStatus::Collected { .. } => match source.load_report(index) {
                    Ok((report, path)) => Host::Collected(Arc::new(report), path),
                    Err(error) => Host::Unavailable(approval_text_preview(&error.to_string(), 200)),
                },
            });
        }
        let columns: Vec<_> = hosts
            .iter()
            .map(|host| match host {
                Host::Collected(report, _) => peers::Column::Report(report),
                Host::Unavailable(_) => peers::Column::Unavailable,
                Host::Failed => peers::Column::Failed,
            })
            .collect();
        Some(Arc::new(Self {
            source,
            summary: peers::markdown(&columns),
            hosts: Some(hosts),
        }))
    }

    fn reading(
        self: &Arc<Self>,
        index: usize,
        metric: TriageMetric,
        title: &str,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let Host::Collected(report, _) = self.hosts.as_ref()?.get(index)? else {
            return None;
        };
        let reading = peers::reading(report, metric)?;
        let finding_index = reading.index;
        let endpoint = &self.source.targets()[index].endpoint;
        let mut value = approval_text_preview(&reading.finding.value, 96);
        if reading.partial {
            value.push_str(" · Partial");
        }
        let page = self.clone();
        Some(
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Left)
                .automation_name(format!("{title} for {endpoint} · {value}"))
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| {
                    message(Action::HostMetric(page.clone(), index, finding_index))
                }))
                .content(label(&value)),
        )
    }

    fn actions(
        self: &Arc<Self>,
        idle: bool,
        can_review: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let review = self.clone();
        let copy = self.clone();
        let enabled = idle && self.summary.is_some();
        KeyedView::new("host-note",
            Grid::new().columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .column_spacing(4.0).children((
                label("Select a reading for its source. Peaks can occur at different times. A dash means no reading."),
                title_tools::button("Review host metrics")
                    .grid_column(1)
                    .is_enabled(enabled && can_review)
                    .on_click(ctx.callback(move |_| message(Action::ReviewHostMetrics(review.clone()))))
                    .content(FontIcon::new().glyph("\u{e8bd}"))
                    .tooltip_with(title_tools::below("Preview numbered hosts and readings in Analysis without names or source output")),
                title_tools::button("Copy host metrics")
                    .grid_column(2)
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| message(Action::CopyHostMetrics(copy.clone()))))
                    .content(FontIcon::new().glyph("\u{e8c8}"))
                    .tooltip_with(title_tools::below("Copy numbered hosts and readings as Markdown without names or source output")),
            )))
    }

    pub(super) fn append_metrics(
        self: &Arc<Self>,
        fields: &mut Vec<KeyedView>,
        idle: bool,
        can_review: bool,
        width: f64,
        ctx: &ViewContext<TerminalApp>,
    ) {
        let Some(hosts) = &self.hosts else { return };
        fields.push(self.actions(idle, can_review, ctx));
        let metrics = peers::metrics();
        let group_size = columns(width, hosts.len());
        for (group, rows) in hosts.chunks(group_size).enumerate() {
            let mut cells = Vec::new();
            for (row, title) in std::iter::once("Host")
                .chain(metrics.map(|(_, label)| label))
                .enumerate()
            {
                cells.push(KeyedView::new(
                    format!("metric-{row}"),
                    label(title)
                        .grid_row(row as i32)
                        .font_weight(FontWeight::SEMI_BOLD)
                        .vertical_alignment(VerticalAlignment::Center),
                ));
            }
            for (offset, host) in rows.iter().enumerate() {
                let index = group * group_size + offset;
                let endpoint = &self.source.targets()[index].endpoint;
                let col = offset as i32 + 1;
                cells.push(KeyedView::new(
                    format!("host-{index}"),
                    host.header(&format!("Host {} · {endpoint}", index + 1), col),
                ));
                for (row, (metric, title)) in metrics.into_iter().enumerate() {
                    let cell = self.reading(index, metric, title, idle, ctx);
                    cells.push(KeyedView::new(
                        format!("reading-{index}-{row}"),
                        Border::new()
                            .grid_column(col)
                            .grid_row(row as i32 + 1)
                            .vertical_alignment(VerticalAlignment::Center)
                            .content(cell.unwrap_or_else(|| label("—").opacity(0.55).into())),
                    ));
                }
            }
            let grid = Grid::new()
                .row_spacing(5.0)
                .column_spacing(8.0)
                .columns(
                    std::iter::once(GridLength::Star(0.82))
                        .chain(std::iter::repeat_n(GridLength::STAR, rows.len())),
                )
                .rows(std::iter::repeat_n(GridLength::Auto, metrics.len() + 1))
                .keyed_children(cells);
            fields.push(KeyedView::new(format!("host-metrics-{group}"), grid));
        }
    }
}

fn label(text: &str) -> TextBlock {
    TextBlock::new()
        .text(text)
        .font_size(13.0)
        .text_wrapping(TextWrapping::Wrap)
}

impl Host {
    fn header(&self, endpoint: &str, col: i32) -> View {
        let mut fields = vec![KeyedView::new(
            "name",
            label(endpoint).font_weight(FontWeight::SEMI_BOLD),
        )];
        match self {
            Host::Collected(report, _) => {
                let collection = &report.collection;
                if let Some(time) = compact_local_window(
                    Some(collection.started_unix_ms),
                    Some(collection.finished_unix_ms),
                ) {
                    fields.push(KeyedView::new("time", label(&time)));
                }
                fields.push(KeyedView::new("coverage", label(&coverage_summary(report))));
            }
            Host::Unavailable(error) => {
                fields.push(KeyedView::new(
                    "unavailable",
                    label("Report unavailable").tooltip_with(title_tools::below(error)),
                ));
            }
            Host::Failed => fields.push(KeyedView::new("failed", label("Collection failed"))),
        }
        StackPanel::new()
            .grid_column(col)
            .spacing(3.0)
            .keyed_children(fields)
    }
}

fn columns(width: f64, hosts: usize) -> usize {
    // Keep a four-host batch in two equal groups when it cannot fit on one row.
    let fit = ((width - 150.0) / 148.0) as usize;
    if fit >= hosts {
        hosts
    } else if fit >= 2 {
        2
    } else {
        1
    }
}

impl Panel {
    pub(in crate::app::triage) fn current_batch(&self, page: &Arc<BatchView>) -> bool {
        self.pending.is_none()
            && matches!(&self.content, Some(Content::Batch(current)) if Arc::ptr_eq(current, page))
    }

    pub(in crate::app::triage) fn open_member(
        &mut self,
        page: Arc<BatchView>,
        report: Arc<TriageReport>,
        path: PathBuf,
    ) {
        self.load_report(report, Some(path), None);
        self.batch_return = Some(page);
        self.status = Some("Opened Linux triage report".into());
    }

    pub(in crate::app::triage) fn toggle_host_metrics(
        &mut self,
        page: Arc<BatchView>,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        if page.expanded() {
            self.load_batch(page.source.clone());
            return;
        }
        let ticket = self.begin("Reading host metrics…");
        let rejected = message(Action::Finished(
            ticket.clone(),
            Err("Batch reader unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = BatchView::read(page.source.clone(), || scope.is_cancelled())
                    .map(Outcome::HostMetrics);
                message(Action::Finished(ticket, Ok(result)))
            },
            rejected,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_metrics_keep_missing_reports_separate_from_collection_failures() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("summary.json");
        std::fs::write(
            &path,
            serde_json::json!({
                "kind": "w11term-linux-triage-batch", "schema_version": 1, "outcome": "partial",
                "targets": [
                    {"pane": 1, "connection_generation": 2, "endpoint": "dev@first:22",
                     "status": "collected", "report": "host-01.json"},
                    {"pane": 2, "connection_generation": 3, "endpoint": "dev@second:22",
                     "status": "failed", "error": "Unavailable"}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let source = Arc::new(TriageBatch::load(&path).unwrap());
        assert!(BatchView::read(source.clone(), || true).is_none());
        let view = BatchView::read(source, || false).unwrap();
        assert!(matches!(
            view.hosts.as_deref(),
            Some([Host::Unavailable(_), Host::Failed])
        ));
        assert!(view.report(0).is_none());
        assert!(view.report(1).is_none());
    }

    #[test]
    fn batch_metrics_keep_host_columns_readable_when_narrow() {
        assert_eq!(columns(265.0, 4), 1);
        assert_eq!(columns(520.0, 4), 2);
        assert_eq!(columns(680.0, 4), 2);
        assert_eq!(columns(680.0, 3), 3);
        assert_eq!(columns(1000.0, 4), 4);
    }
}
