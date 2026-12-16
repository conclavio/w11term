//! A report link stays in this tab. Saved transcripts only contain reviewed text.
use super::*;
use crate::app::triage::Focus;
use w11term::triage_comparison::status_label;

pub(super) mod report;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SampleTarget {
    tab: TabId,
    sequence: u64,
    turns: usize,
    limit: usize,
    sample: usize,
    line: Option<Focus>,
}

impl PageState {
    pub(super) fn linked_report(&self, report: &Arc<TriageReport>) -> bool {
        self.task == Some(Task::Triage)
            && self.conversation_visible()
            && self.report.ptr_eq(&Arc::downgrade(report))
    }
}

impl TerminalApp {
    pub(super) fn report_conversation(
        &self,
        tab: TabId,
        sequence: u64,
        turns: usize,
    ) -> Option<(&PageState, &Arc<TriageReport>)> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        let report = self.triage.report_source()?;
        (self.tabs.active_id()? == tab
            && page.sequence == sequence
            && page.turns.len() == turns
            && page.linked_report(report))
        .then_some((page, report))
    }

    pub(super) fn reveal_report(&mut self) {
        self.command_reference.close();
        self.set_diagnostics_drawer(Some(diagnostics::Drawer::Triage));
    }

    fn selected_triage_sample(&self) -> Option<(SampleTarget, &TriageReport)> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        let (report, sample, line) = self.triage.report_selection()?;
        if !page.linked_report(report) || !page.can_attach() {
            return None;
        }
        Some((
            SampleTarget {
                tab: self.tabs.active_id()?,
                sequence: page.sequence,
                turns: page.turns.len(),
                limit: page.input_limit.bytes(),
                sample,
                line,
            },
            report,
        ))
    }

    pub(in crate::app) fn attach_sample_button(&self, ctx: &ViewContext<Self>) -> View {
        let Some((target, _)) = self.selected_triage_sample() else {
            return View::empty();
        };
        let label = "Attach triage sample to follow-up";
        title_tools::button(label)
            .grid_column(1)
            .on_click(ctx.callback(move |_| message(Action::AttachSample(target))))
            .content(
                FontIcon::new()
                    .glyph("\u{e723}")
                    .tooltip_with(title_tools::below(label)),
            )
    }

    pub(super) fn attach_triage_sample(&mut self, target: SampleTarget) {
        let Some((_, report)) = self
            .selected_triage_sample()
            .filter(|(current, _)| *current == target)
        else {
            return;
        };
        let Some(triage_sample) = excerpt(report, target.sample, target.line, target.limit) else {
            return;
        };
        if let Some(page) = self.openrouter_page(target.tab) {
            page.stage_excerpt(Attachment::TriageSample { triage_sample });
        }
    }
}

fn excerpt(
    report: &TriageReport,
    index: usize,
    line: Option<Focus>,
    limit: usize,
) -> Option<String> {
    let sample = report.collection.samples.get(index)?;
    let exit = sample
        .exit_status
        .map_or_else(|| "unavailable".into(), |n| n.to_string());
    let mut text = format!(
        "Linux performance sample · {} · {} · Exit {exit}\n",
        sample.id,
        status_label(sample.status)
    );
    if sample.stdout.text.is_empty() && sample.stderr.text.is_empty() {
        text.push_str("No output was captured.\n");
    }
    // Reserve space for both streams so a long stdout cannot hide a short error.
    let (out, err) = match line {
        Some(Focus::Stderr(n)) => (None, Some(n)),
        Some(Focus::Stdout(n) | Focus::Finding(n)) => (Some(n), None),
        None => (None, None),
    };
    let streams = [
        ("stdout", &sample.stdout, out),
        ("stderr", &sample.stderr, err),
    ];
    let count = streams
        .iter()
        .filter(|(_, output, _)| !output.text.is_empty() || output.at_byte_limit)
        .count();
    let budget = (limit - text.len()) / count.max(1);
    for (name, output, focus) in streams {
        if !output.text.is_empty() || output.at_byte_limit {
            let _ = writeln!(text, "\n{} {name} excerpt", sample.id);
            if output.at_byte_limit {
                text.push_str("[Capture byte limit reached]\n");
            }
            append_lines(&mut text, &output.text, focus, budget - 128);
        }
    }
    Some(text)
}

fn append_lines(text: &mut String, source: &str, focus: Option<usize>, budget: usize) {
    let end = text.len() + budget;
    // At most five preceding rows, so the selected finding fits even when
    // every row needs shortening. Keep the source line numbers unchanged.
    let first = focus.unwrap_or(1).saturating_sub(6);
    if first > 0 {
        text.push_str("[Earlier lines omitted]\n");
    }
    for (index, row) in source.lines().enumerate().skip(first) {
        let safe = display_safe(clip(row, 512)).replace('\r', "\\r");
        let body = clip(&safe, 512);
        let suffix = if row.len() > 512 || body.len() < safe.len() {
            " […]"
        } else {
            ""
        };
        if text.len() + body.len() + suffix.len() + 48 > end {
            text.push_str("[Later lines omitted]\n");
            break;
        }
        let _ = writeln!(text, "{}: {body}{suffix}", index + 1);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in crate::app::openrouter_assistance) fn report() -> Arc<TriageReport> {
        let ids = [
            "uptime", "dmesg", "vmstat", "mpstat", "pidstat", "iostat", "free", "sar-dev",
            "sar-tcp", "top",
        ];
        let probes: Vec<_> = ids
            .iter()
            .map(|id| {
                serde_json::json!({
                    "id": id, "command": "private command", "sampling": "private interval"
                })
            })
            .collect();
        let long_output = "雪".repeat(400) + "\n" + &"row\n".repeat(5000);
        let samples: Vec<_> = ids.iter().map(|id| serde_json::json!({
            "id": id, "status": "failed", "exit_status": 2,
            "stdout": {"text": if *id == "vmstat" { long_output.as_str() } else { "unrelated" }, "at_byte_limit": true},
            "stderr": {"text": "first\nsecond", "at_byte_limit": false}
        })).collect();
        Arc::new(serde_json::from_value(serde_json::json!({
            "version": 1,
            "target": { "connection_generation": 1, "host": "private-host", "user": "private-user", "port": 22,
                "host_key_fingerprint": "private key", "deadline_seconds": 60, "max_bytes_per_stream": 16384, "probes": probes },
            "collection": {"started_unix_ms":1,"finished_unix_ms":2,"supervisor_status":0,"samples":samples}
        })).unwrap())
    }

    #[test]
    fn excerpts_reserve_error_space_and_keep_the_selected_finding_in_view() {
        let source = report();
        let text = excerpt(&source, 2, None, openrouter::MAX_INPUT).unwrap();
        assert!(text.len() <= openrouter::MAX_INPUT);
        assert!(text.contains("vmstat · Failed · Exit 2"));
        assert!(text.contains("Capture byte limit reached") && text.contains("雪 […]"));
        assert!(text.contains("5001: row\n") && !text.contains("Later lines omitted"));
        assert!(text.contains("vmstat stderr excerpt\n1: first\n2: second"));
        assert!(!text.contains("private") && !text.contains("unrelated"));
        let small = excerpt(&source, 2, None, 16 * 1024).unwrap();
        assert!(small.len() <= 16 * 1024 && small.contains("[Later lines omitted]"));
        assert!(small.contains("vmstat stderr excerpt\n1: first\n2: second"));
        let near = excerpt(&source, 2, Some(Focus::Finding(4010)), 16 * 1024).unwrap();
        assert!(near.contains("[Earlier lines omitted]\n4005: row\n"));
        assert!(near.contains("4010: row\n") && !near.contains("雪"));
        assert!(excerpt(&source, 10, None, openrouter::MAX_INPUT).is_none());
    }

    #[test]
    fn report_links_follow_only_the_live_source_and_survive_a_switch_in_this_tab() {
        let original = report();
        let mut page = PageState::default();
        page.task = Some(Task::Triage);
        page.report = Arc::downgrade(&original);
        page.question = "keep my draft".into();
        assert!(page.linked_report(&original));
        assert!(!page.linked_report(&report()));
        page.switch_away();
        assert!(!page.linked_report(&original));
        page.resume(page.sequence);
        assert!(page.linked_report(&original));
        drop(original);
        assert!(page.report.upgrade().is_none());
    }
}
