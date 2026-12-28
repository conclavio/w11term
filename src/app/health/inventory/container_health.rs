use super::container_events::{Choice, Picker};
use super::*;

const OUTPUT_PREVIEW_BYTES: usize = 8 * 1024;
const OUTPUT_PREVIEW_LINES: usize = 128;

pub(super) struct History {
    pub requested: bool,
    checks: Option<ContainerHealthChecks>,
    choice: Choice,
    error: Option<String>,
}

impl History {
    pub fn new() -> Self {
        Self {
            requested: true,
            checks: None,
            choice: Choice::default(),
            error: None,
        }
    }

    pub fn select(&mut self, choice: &Choice) {
        if !self.requested {
            self.choice.select(choice);
        }
    }

    pub fn selected_event(&self, choice: &Choice) -> Option<LogEvent> {
        if self.requested || self.error.is_some() {
            return None;
        }
        self.choice.event(choice)
    }

    pub fn finish(&mut self, result: Result<ContainerHealthChecks, String>) {
        match result {
            Ok(checks) => {
                let selected = self
                    .checks
                    .as_ref()
                    .and_then(|checks| checks.state.as_ref())
                    .filter(|_| self.choice.index != 0)
                    .and_then(|state| state.runs.get(self.choice.index));
                let index = match (selected, &checks.state) {
                    (Some(run), Some(state)) => {
                        state.runs.iter().position(|item| item == run).unwrap_or(0)
                    }
                    _ => 0,
                };
                let choices = checks
                    .state
                    .iter()
                    .flat_map(|state| &state.runs)
                    .map(|run| (run_label(run), run_event(run)))
                    .collect();
                self.choice = Choice { choices, index };
                self.checks = Some(checks);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn fields(
        &self,
        pending: bool,
        allow_logs: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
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
        let Some(run) = state.runs.get(self.choice.index) else {
            fields.push(KeyedView::new(
                "health-empty",
                caption("Docker has not reported any completed health checks."),
            ));
            return fields;
        };
        fields.push(KeyedView::new(
            "health-run",
            self.choice.picker(
                Picker::Health {
                    loading,
                    allow_logs: allow_logs && self.error.is_none(),
                },
                ctx,
            ),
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

fn run_event(run: &ContainerHealthCheck) -> Option<LogEvent> {
    if matches!((run.started, run.finished), (Some(start), Some(end)) if end < start) {
        return None;
    }
    LogEvent::new(run.finished.or(run.started)?)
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
    fn log_window_uses_completion_then_start_and_skips_unreliable_times() {
        let start = chrono::DateTime::from_timestamp(1_782_864_300, 987_654_321).unwrap();
        let end = start + chrono::TimeDelta::milliseconds(120);
        let mut check = ContainerHealthCheck {
            started: Some(start),
            finished: Some(end),
            exit_code: Some(1),
            output: None,
        };
        assert_eq!(run_event(&check).unwrap().at, end);
        check.finished = Some(start - chrono::TimeDelta::nanoseconds(1));
        assert_eq!(run_event(&check), None);
        check.finished = None;
        assert_eq!(run_event(&check).unwrap().at, start);
        check.started = None;
        assert_eq!(run_event(&check), None);
    }

    #[test]
    fn check_logs_require_the_visible_run_even_after_a_refresh() {
        let checks = || {
            serde_json::from_value::<ContainerHealthChecks>(serde_json::json!({
                "id": "f".repeat(64), "configured": true,
                "state": { "runs": [
                    {"finished":"2026-07-01T00:05:02Z", "exit_code":1},
                    {"finished":"2026-07-01T00:05:00Z", "exit_code":0},
                    {"exit_code":1}
                ] }
            }))
            .unwrap()
        };
        let mut history = History::new();
        history.requested = false;
        history.finish(Ok(checks()));
        let mut choice = history.choice.clone();
        assert_eq!(
            history.selected_event(&choice).unwrap().at.timestamp(),
            1_782_864_302
        );
        choice.index = 1;
        assert!(history.selected_event(&choice).is_none());
        history.select(&choice);
        assert_eq!(
            history.selected_event(&choice).unwrap().at.timestamp(),
            1_782_864_300
        );
        history.requested = true;
        assert!(history.selected_event(&choice).is_none());
        history.requested = false;
        history.finish(Err("container changed".into()));
        assert!(history.selected_event(&choice).is_none());
        history.finish(Ok(checks()));
        assert_eq!(history.choice.index, 1);
        assert!(history.selected_event(&choice).is_none());
        choice.index = 0;
        history.select(&choice);
        assert_eq!(history.choice.index, 1);
        let mut current = history.choice.clone();
        current.index = 2;
        history.select(&current);
        assert!(history.selected_event(&current).is_none());
    }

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
