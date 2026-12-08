use super::*;

const OUTPUT_PREVIEW_BYTES: usize = 8 * 1024;
const OUTPUT_PREVIEW_LINES: usize = 128;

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
        let (output, truncated) = output_preview(run.output.as_deref());
        if truncated {
            fields.push(KeyedView::new(
                "health-output-preview",
                caption("Check output preview truncated"),
            ));
        }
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

fn output_preview(output: Option<&str>) -> (String, bool) {
    let output = output
        .filter(|output| !output.is_empty())
        .unwrap_or("No output recorded");
    // Bound both the text passed through escaping and the number of native
    // runs and line breaks built from it.
    let end = output.floor_char_boundary(output.len().min(OUTPUT_PREVIEW_BYTES));
    let prefix = &output[..end];
    let end = prefix
        .match_indices(['\r', '\n'])
        .filter(|&(index, separator)| {
            separator == "\n" || prefix.as_bytes().get(index + 1) != Some(&b'\n')
        })
        .nth(OUTPUT_PREVIEW_LINES - 1)
        .map_or(end, |(index, _)| index);
    (triage::display_output(&output[..end]), end < output.len())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_output_keeps_unicode_indentation_and_line_breaks() {
        let input = "Probe failed 雪\r\n  detail:\t\u{202e}\x1b\n";
        let (text, truncated) = output_preview(Some(input));
        assert_eq!(text, "Probe failed 雪\r\n  detail:\t\\u{202e}\\u{1b}\n");
        assert!(!truncated);
        assert_eq!(output_preview(None), ("No output recorded".into(), false));
        assert_eq!(
            output_preview(Some("")),
            ("No output recorded".into(), false)
        );
    }

    #[test]
    fn preview_byte_limit_does_not_split_a_unicode_character() {
        let exact = format!("{}雪", "x".repeat(OUTPUT_PREVIEW_BYTES - '雪'.len_utf8()));
        assert_eq!(output_preview(Some(&exact)), (exact, false));

        let prefix = "x".repeat(OUTPUT_PREVIEW_BYTES - 2);
        let input = format!("{prefix}雪 after the limit");
        assert_eq!(output_preview(Some(&input)), (prefix, true));
    }

    #[test]
    fn preview_line_limit_keeps_the_first_rows() {
        let exact = format!(
            "{}last retained row",
            "line\r\n".repeat(OUTPUT_PREVIEW_LINES - 1)
        );
        let (preview, truncated) = output_preview(Some(&exact));
        assert_eq!(preview, exact);
        assert!(!truncated);

        for ending in ['\n', '\r'] {
            let input = format!("{exact}{ending}later omitted row");
            let (preview, truncated) = output_preview(Some(&input));
            assert_eq!(preview, exact);
            assert!(truncated);
        }
    }
}
