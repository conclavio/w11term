use super::*;

pub(super) struct History {
    visit: Arc<()>,
    pub requested: bool,
    checks: Option<ContainerHealthChecks>,
    selected: usize,
    error: Option<String>,
}

impl History {
    pub fn new() -> Self {
        Self {
            visit: Arc::new(()),
            requested: true,
            checks: None,
            selected: 0,
            error: None,
        }
    }

    pub fn select(&mut self, visit: &Arc<()>, index: usize) {
        if Arc::ptr_eq(&self.visit, visit)
            && self
                .checks
                .as_ref()
                .and_then(|checks| checks.state.as_ref())
                .is_some_and(|state| index < state.runs.len())
        {
            self.selected = index;
        }
    }

    pub fn finish(&mut self, result: Result<ContainerHealthChecks, String>) {
        match result {
            Ok(checks) => {
                let selected = self
                    .checks
                    .as_ref()
                    .and_then(|checks| checks.state.as_ref())
                    .filter(|_| self.selected != 0)
                    .and_then(|state| state.runs.get(self.selected));
                self.selected = match (selected, &checks.state) {
                    (Some(run), Some(state)) => {
                        state.runs.iter().position(|item| item == run).unwrap_or(0)
                    }
                    _ => 0,
                };
                self.checks = Some(checks);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn fields(&self, pending: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let loading = self.requested || pending;
        let mut fields = Vec::new();
        if loading {
            fields.push(KeyedView::new(
                "health-loading",
                caption("Reading Docker health checks…"),
            ));
        }
        if let Some(error) = &self.error {
            let error = triage::display_output(error);
            let text = if self.checks.is_some() {
                format!("Previous result · {error}")
            } else {
                error
            };
            fields.push(KeyedView::new("health-error", caption(&text)));
        }
        let Some(checks) = &self.checks else {
            return fields;
        };
        let Some(state) = &checks.state else {
            let message = if checks.configured {
                "Docker has not reported any completed health checks."
            } else {
                "Docker reports no health check for this container."
            };
            fields.push(KeyedView::new("health-empty", caption(message)));
            return fields;
        };
        if let Some(status) = &state.status {
            fields.push(KeyedView::new(
                "health-status",
                caption(&format!("Health · {}", diagnostics::safe_text(status))),
            ));
        }
        if let Some(streak) = state.failing_streak {
            fields.push(KeyedView::new(
                "health-streak",
                caption(&format!("Consecutive failures · {streak}")),
            ));
        }
        let Some(run) = state.runs.get(self.selected) else {
            fields.push(KeyedView::new(
                "health-empty",
                caption("Docker has not reported any completed health checks."),
            ));
            return fields;
        };
        let visit = self.visit.clone();
        fields.push(KeyedView::new(
            "health-run",
            ComboBox::new()
                .automation_name("Health check run")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_enabled(!loading)
                .items_source(state.runs.iter().map(run_label))
                .selected_index(Some(self.selected))
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        message(Action::SelectContainerHealthCheck(visit.clone(), index))
                    })
                })),
        ));
        if let (Some(started), Some(finished)) = (run.started, run.finished)
            && finished >= started
        {
            let millis = (finished - started).num_milliseconds();
            fields.push(KeyedView::new(
                "health-duration",
                caption(&format!("Duration · {millis} ms")),
            ));
        }
        fields.push(KeyedView::new(
            "health-output-label",
            caption("Check output"),
        ));
        let output = run
            .output
            .as_deref()
            .filter(|output| !output.is_empty())
            .map_or_else(|| "No output recorded".into(), triage::display_output);
        let mut text = Vec::new();
        for (index, line) in output.split('\n').enumerate() {
            if index > 0 {
                text.push(RichTextInline::LineBreak);
            }
            text.push(RichTextInline::Run(RichTextRun {
                text: line.strip_suffix('\r').unwrap_or(line).to_owned(),
                ..Default::default()
            }));
        }
        fields.push(KeyedView::new(
            "health-output",
            RichTextBlock::new()
                .automation_id("docker-health-check-output")
                .automation_name("Health check output")
                .font_family("Consolas")
                .text_wrapping(TextWrapping::Wrap)
                .is_text_selection_enabled(true)
                .paragraphs(RichText::single_paragraph(text)),
        ));
        fields
    }
}

fn run_label(run: &ContainerHealthCheck) -> String {
    let time = run
        .finished
        .or(run.started)
        .map_or_else(|| "Time unavailable".into(), inspection::local_time);
    let exit = run.exit_code.map_or_else(
        || "Exit status unavailable".into(),
        |code| format!("Exit {code}"),
    );
    format!("{time} · {exit}")
}
