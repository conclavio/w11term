//! Only resolve numbered evidence in the approved conversation, on its live report.
use super::*;
use crate::app::triage::Focus;
use std::collections::BTreeSet;

// This mapping never comes from a provider response. Approve only an
// intact generated table, including its direction and numbered references.
#[derive(Clone)]
pub(super) struct ReviewedTable {
    position: triage::TablePosition,
    digest: [u8; 32],
    approved: bool,
}

impl ReviewedTable {
    pub(super) fn new(excerpt: &triage::Excerpt) -> Option<Self> {
        Some(Self {
            position: excerpt.table.clone()?,
            digest: triage_changes::table_digest(&excerpt.text),
            approved: false,
        })
    }

    pub(super) fn approve(&mut self, text: &str) {
        self.approved = self.digest == triage_changes::table_digest(text);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Reference {
    sample: usize,
    focus: Focus,
}

#[derive(Clone, Copy)]
pub struct Target {
    tab: TabId,
    sequence: u64,
    turns: usize,
    reference: Reference,
}

pub(super) fn number(s: &str) -> Option<usize> {
    if s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn sample_index(report: &TriageReport, name: &str) -> Option<usize> {
    report.collection.samples.iter().position(|s| s.id == name)
}

fn reference(report: &TriageReport, id: &str, stream: &str, n: &str) -> Option<Reference> {
    let sample = sample_index(report, id)?;
    let focus = match stream {
        "stdout" => Focus::Stdout(number(n)?),
        "stderr" => Focus::Stderr(number(n)?),
        _ => return None,
    };
    Some(Reference { sample, focus })
}

fn reviewed_rows(
    report: &TriageReport,
    text: &str,
    original: bool,
    rows: &mut BTreeSet<Reference>,
) {
    let mut section = None;
    let mut findings = false;
    for row in text.split(['\n', '\r']) {
        if row == "Locally observed findings" && original {
            section = None;
            findings = true;
        } else if let Some(header) = row.strip_suffix(" excerpt")
            && let Some((id, stream @ ("stdout" | "stderr"))) = header.split_once(' ')
        {
            section = Some((id, stream));
            findings = false;
        } else if let Some((id, stream)) = section {
            if let Some((n, _)) = row.split_once(": ")
                && let Some(item) = reference(report, id, stream, n)
            {
                rows.insert(item);
            }
        } else if findings
            && let Some((id, rest)) = row.split_once(" line ")
            && let Some((n, _)) = rest.split_once(": ")
            && let Some(item) = reference(report, id, "stdout", n)
            && report
                .findings
                .iter()
                .take(40)
                .any(|f| f.sample_id == id && f.stdout_line.map(Focus::Stdout) == Some(item.focus))
        {
            rows.insert(item);
        }
    }
}

fn resolve(report: &TriageReport, rows: &BTreeSet<Reference>, reply: &str) -> Vec<Reference> {
    let mut sources = Vec::new();
    let mut seen = BTreeSet::new();
    for part in reply.split('[').skip(1) {
        if let Some((token, _)) = clip(part, 48).split_once(']')
            && let Some((id, rest)) = token.split_once(':')
            && let Some((stream, line)) = rest.split_once(':')
            && let Some(item) = reference(report, id, stream, line)
            && rows.contains(&item)
            && seen.insert(item)
            && item.focus.exists(report, item.sample)
        {
            sources.push(item);
            if sources.len() == 8 {
                break;
            }
        }
    }
    sources
}

impl PageState {
    fn last_table(&self) -> Option<&triage::TablePosition> {
        self.turns.last()?;
        // An edited attachment invalidates this shortcut. Never silently
        // substitute a table from an earlier turn.
        let last = self
            .turns
            .iter()
            .rev()
            .find_map(|turn| match &turn.output {
                Some(CapturedOutput::TriageTable(table)) => Some(table),
                _ => None,
            })
            .or(self.report_table.as_ref())?;
        last.approved.then_some(&last.position)
    }

    pub(super) fn triage_table_button(
        &self,
        id: TabId,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        if !self.linked_report(app.triage.report_source()?) {
            return None;
        }
        let (label, hint) = match self.last_table()? {
            triage::TablePosition::Pair(pair) if app.triage.active_pair() != Some(*pair) => (
                "Show pinned comparison",
                "Show pinned comparison · Restore the last reviewed intervals in this report",
            ),
            triage::TablePosition::Ranking(ranking) if !ranking.active(&app.triage) => (
                "Show reviewed ranking",
                "Show reviewed ranking · Restore the filter, page, order and interval selection",
            ),
            _ => return None,
        };
        let sequence = self.sequence;
        let turns = self.turns.len();
        Some(
            title_tools::button(label)
                .grid_column(2)
                .on_click(
                    ctx.callback(move |_| message(Action::ShowTriageTable(id, sequence, turns))),
                )
                .content(FontIcon::new().glyph("\u{e81c}"))
                .tooltip_with(title_tools::below(hint)),
        )
    }

    fn citations(&self, report: &Arc<TriageReport>) -> Vec<Reference> {
        let Some(last) = self.turns.last() else {
            return Vec::new();
        };
        if !self.linked_report(report) || !last.reply.text.contains('[') {
            return Vec::new();
        }
        let mut rows = BTreeSet::new();
        reviewed_rows(report, &self.evidence, true, &mut rows);
        for turn in &self.turns {
            if let Some(Attachment::TriageSample { triage_sample }) = &turn.attachment {
                reviewed_rows(report, triage_sample, false, &mut rows);
            }
        }
        resolve(report, &rows, &last.reply.text)
    }

    pub(super) fn citation_fields(
        &self,
        id: TabId,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
        fields: &mut Vec<KeyedView>,
    ) {
        let mut buttons = Vec::new();
        let mut add = |label: String, click| {
            buttons.push(KeyedView::new(
                buttons.len(),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name(format!("Inspect {label}"))
                    .on_click(click)
                    .content(label),
            ));
        };
        let interval_log = self.linked_interval_log(app);
        let mut original = View::empty();
        if self.task == Some(Task::LogEntry) || interval_log || self.linked_comparison_log(app) {
            for citation in self.log_citations(id, app) {
                add(
                    format!("log line {}", citation.number),
                    ctx.callback(move |_| message(Action::InspectLog(citation))),
                );
            }
        } else if self.task == Some(Task::LogComparison) {
            for citation in self.compared_log_citations(id, app) {
                add(
                    citation.label(),
                    ctx.callback(move |_| message(Action::InspectComparedLog(citation))),
                );
            }
        } else if self.task == Some(Task::LogTimeline) {
            for citation in self.timeline_citations(id, app) {
                add(
                    format!("timeline event {}", citation.number),
                    ctx.callback(move |_| message(Action::InspectTimelineEvent(citation))),
                );
            }
        } else if self.task == Some(Task::SyscallSummary) {
            for (citation, label) in self.timing_citations(id, app) {
                add(
                    label,
                    ctx.callback(move |_| message(Action::InspectTiming(citation))),
                );
            }
        } else if self.task == Some(Task::SyscallComparison) {
            for citation in self.syscall_citations(id, app) {
                add(
                    citation.label(),
                    ctx.callback(move |_| message(Action::InspectSyscall(citation))),
                );
            }
        } else if matches!(
            self.task,
            Some(Task::PacketComparison | Task::PacketInterval)
        ) {
            for (citation, label) in self.packet_citations(id, app) {
                add(
                    label,
                    ctx.callback(move |_| message(Action::InspectPacket(citation))),
                );
            }
        } else if self.task == Some(Task::WatchComparison) {
            for (citation, label) in self.watch_citations(id, app) {
                add(
                    label,
                    ctx.callback(move |_| message(Action::InspectWatch(citation))),
                );
            }
        } else if self.task == Some(Task::TriageComparison) {
            for citation in self.triage_citations(id, app) {
                add(
                    citation.label(),
                    ctx.callback(move |_| message(Action::InspectTriageChange(citation))),
                );
            }
        } else if self.task == Some(Task::CpuComparison) {
            for citation in self.cpu_change_citations(id, app) {
                add(
                    citation.label(),
                    ctx.callback(move |_| message(Action::InspectCpuChange(citation))),
                );
            }
        } else if self.task == Some(Task::CpuProfile) {
            for citation in self.cpu_citations(id, app) {
                add(
                    format!("CPU frame {}", citation.number),
                    ctx.callback(move |_| message(Action::InspectCpu(citation))),
                );
            }
        } else if self.task == Some(Task::HealthInterval) {
            for citation in self.process_citations(id, app) {
                add(
                    format!("process P{}", citation.number),
                    ctx.callback(move |_| message(Action::InspectProcess(citation))),
                );
                if self.process_focus == Some(citation)
                    && self.expanded.contains(&Section::Citations)
                {
                    original = citation.view(self, app);
                }
            }
            for (citation, label) in self.interval_citations(id, app) {
                add(
                    format!("interval · {label}"),
                    ctx.callback(move |_| message(Action::InspectInterval(citation))),
                );
            }
        } else if matches!(
            self.task,
            Some(Task::ProcessStorage | Task::ProcessStorageComparison)
        ) {
            for citation in self.storage_citations(id, app) {
                add(
                    citation.label(),
                    ctx.callback(move |_| message(Action::InspectStorage(citation))),
                );
                if self.storage_focus == Some(citation)
                    && self.expanded.contains(&Section::Citations)
                {
                    original = citation.view(self, app);
                }
            }
        } else if self.task == Some(Task::ProcessMemoryHistory) {
            for citation in self.memory_citations(id, app) {
                add(
                    citation.label(),
                    ctx.callback(move |_| message(Action::InspectMemory(citation))),
                );
            }
        } else if let Some(report) = app.triage.report_source() {
            for reference in self.citations(report) {
                let target = Target {
                    tab: id,
                    sequence: self.sequence,
                    turns: self.turns.len(),
                    reference,
                };
                add(
                    format!(
                        "{} · {}",
                        report.collection.samples[reference.sample].id,
                        reference.focus.label()
                    ),
                    ctx.callback(move |_| message(Action::InspectCitation(target))),
                );
            }
        }
        for target in self.output_citations(id, app) {
            add(
                target.label(),
                ctx.callback(move |_| message(Action::InspectOutput(target))),
            );
            if self.output_focus == Some(target) && self.expanded.contains(&Section::Citations) {
                original = target.view(app, ctx);
            }
        }
        if buttons.is_empty() {
            return;
        }
        let title = format!("Cited evidence · {}", buttons.len());
        let hint = if interval_log {
            "Inspect the original log locally, including any text removed before sending. Choose Back to interval to see chart citations."
        } else if self.linked_comparison_log(app) {
            "Inspect the cited log entry locally. The original can include text removed before sending."
        } else if self.task == Some(Task::LogComparison) {
            "Open the original local log, including any redacted text. Before and After use the order in the reviewed request."
        } else if self.task == Some(Task::LogTimeline) {
            "Select the event in the open timeline. The original local entry can include text removed before sending. Clear the timeline filter to restore hidden links."
        } else if self.task == Some(Task::SyscallSummary) {
            "Return to the reviewed ranking and select this syscall. The original calls are visible only in the local viewer."
        } else if self.task == Some(Task::SyscallComparison) {
            "Open the original comparison at this change. A pair link selects the reviewed calls. Local records can include details removed from the request."
        } else if self.task == Some(Task::PacketComparison) {
            "Show this interval in the original chart. The compared scope and conversation filter stay in place."
        } else if self.task == Some(Task::PacketInterval) {
            "Show the selected interval in the original recording. The chart stays on the current scale."
        } else if self.task == Some(Task::WatchComparison) {
            "Open the local host history or the cited watch round. Host numbers follow the reviewed order. Local records include names and addresses omitted from the request."
        } else if self.task == Some(Task::TriageComparison) {
            "Open both original readings locally. A filter that hides the cited row will be cleared. Swap back to the reviewed order to restore links."
        } else if self.task == Some(Task::CpuComparison) {
            "Select the original row in the CPU comparison. The local profile includes names you may have redacted."
        } else if matches!(
            self.task,
            Some(Task::ProcessStorage | Task::ProcessStorageComparison)
        ) {
            "Check the measured rates and local time in the open storage history. Before and After each count from their own first sample."
        } else if self.task == Some(Task::ProcessMemoryHistory) {
            "Select the original reading in Health. Its local details can include counters and paths omitted from the request."
        } else if self.task == Some(Task::CpuProfile) {
            "Zoom to the original call path. The local graph includes names you may have redacted."
        } else if self.task == Some(Task::HealthInterval) {
            "Inspect original readings locally, including details omitted from the request. Process links show names and PIDs here. Interval links keep your current baseline pinned."
        } else if matches!(self.last_table(), Some(triage::TablePosition::Ranking(_))) {
            "Peak and Current citations open the resource chart. Other links open the original line. Local output may include redacted values."
        } else if self.last_table().is_some() {
            "The latest Current line reopens the pinned comparison. Other citations open the original lines. Local output may include redacted values."
        } else {
            "Inspect original lines locally, including any text removed before sending."
        };
        fields.push(KeyedView::new(
            "citations",
            self.expander(id, Section::Citations, ctx)
                .automation_name("Cited evidence")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .slots([
                    SlotView::new(ExpanderSlot::Header, TextBlock::new().text(title)),
                    SlotView::new(
                        ExpanderSlot::Content,
                        StackPanel::new().spacing(4.0).children((
                            TextBlock::new()
                                .text(hint)
                                .text_wrapping(TextWrapping::Wrap),
                            StackPanel::new().keyed_children(buttons),
                            original,
                        )),
                    ),
                ]),
        ));
    }
}

impl TerminalApp {
    pub(super) fn show_triage_table(&mut self, id: TabId, sequence: u64, turns: usize) {
        if let Some((page, _)) = self.report_conversation(id, sequence, turns)
            && let Some(table) = page.last_table().cloned()
        {
            if !self.triage.open {
                self.reveal_report();
            }
            match table {
                triage::TablePosition::Pair(pair) => {
                    self.triage.restore_pinned_pair(pair);
                }
                triage::TablePosition::Ranking(ranking) => {
                    ranking.restore(&mut self.triage);
                }
            }
        }
    }

    pub(super) fn inspect_citation(&mut self, target: Target) {
        if let Some((page, report)) =
            self.report_conversation(target.tab, target.sequence, target.turns)
            && page.citations(report).contains(&target.reference)
        {
            let table = page.last_table().cloned();
            let Reference { sample, focus } = target.reference;
            if !self.triage.open {
                self.reveal_report();
            }
            let opened = match table {
                Some(triage::TablePosition::Pair(pair)) if pair.is_current(sample, focus) => {
                    self.triage.restore_pinned_pair(pair)
                }
                Some(triage::TablePosition::Ranking(ranking)) => {
                    ranking.inspect(&mut self.triage, sample, focus).is_some()
                }
                _ => false,
            };
            if !opened {
                self.triage.inspect_source(sample, focus);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::performance::tests::report;
    use super::*;

    #[test]
    fn triage_pair_navigation_follows_only_reviewed_unedited_turns() {
        let excerpt = |line| triage::Excerpt {
            text: format!("vmstat stdout excerpt\n5: Pinned\n{line}: Current\n"),
            table: Some(triage::TablePosition::for_test(line)),
        };
        let initial = excerpt(3);
        let followup = excerpt(4);
        let report = report();
        let mut page = PageState::default();
        page.task = Some(Task::Triage);
        page.report = Arc::downgrade(&report);
        page.report_table = ReviewedTable::new(&initial);
        page.evidence = initial.text.replace('\n', "\r");
        assert!(page.last_table().is_none());
        let commit = |page: &mut PageState| {
            let output = page.commit_output();
            page.turns.push(Turn {
                question: "Compare".into(),
                reply: Reply {
                    text: "Answer".into(),
                    model: None,
                    truncated: false,
                    usage: None,
                },
                attachment: page.attachment.take(),
                formatted: Default::default(),
                output,
            });
        };
        commit(&mut page);
        assert!(page.last_table() == initial.table.as_ref());
        page.stage_excerpt(Attachment::TriageSample {
            triage_sample: followup.text.clone(),
        });
        page.staged_output = ReviewedTable::new(&followup).map(CapturedOutput::TriageTable);
        assert!(page.last_table() == initial.table.as_ref());
        commit(&mut page);
        assert!(page.last_table() == followup.table.as_ref());
        page.switch_away();
        assert!(page.last_table().is_none());
        page.resume(page.sequence);
        assert!(page.last_table() == followup.table.as_ref());
        page.branch(page.sequence, 1);
        assert!(page.last_table() == initial.table.as_ref());
        page.stage_excerpt(Attachment::TriageSample {
            triage_sample: followup.text.replace("4: Current", "7: Current"),
        });
        page.staged_output = ReviewedTable::new(&followup).map(CapturedOutput::TriageTable);
        commit(&mut page);
        assert!(page.last_table().is_none());
    }

    #[test]
    fn only_supplied_existing_rows_resolve_and_in_reply_order() {
        let report = report();
        let mut rows = BTreeSet::new();
        reviewed_rows(
            &report,
            "Locally observed findings\rtop line 1: forged\rvmstat stdout excerpt\r3: [redacted]\r5: 雪",
            true,
            &mut rows,
        );
        reviewed_rows(
            &report,
            "vmstat stderr excerpt\n1: first\n3: edited line outside capture",
            false,
            &mut rows,
        );
        let reply = "[top:stdout:1] [vmstat:stderr:3] [vmstat:stdout:4] [vmstat:stderr:1] [vmstat:stdout:5] [vmstat:stderr:1] [vmstat:stdout:3]";
        assert_eq!(
            resolve(&report, &rows, reply),
            [
                Reference {
                    sample: 2,
                    focus: Focus::Stderr(1)
                },
                Reference {
                    sample: 2,
                    focus: Focus::Stdout(5)
                },
                Reference {
                    sample: 2,
                    focus: Focus::Stdout(3)
                },
            ]
        );
        let invalid = "[vmstat:stdout:0] [vmstat:stdout:+3] [vmstat:stdout:03] [vmstat:stdout:3:9] [vmstat:stdout:18446744073709551616] [vmstat:stdout:3";
        assert!(resolve(&report, &rows, invalid).is_empty());
    }

    #[test]
    fn sources_are_bounded_and_exclude_pending_or_other_attachments() {
        let original = report();
        let mut page = PageState::default();
        page.task = Some(Task::Triage);
        page.report = Arc::downgrade(&original);
        let text = "vmstat stdout excerpt\n".to_string()
            + &(1..=10).map(|n| format!("{n}: text\n")).collect::<String>();
        page.attachment = Some(Attachment::TriageSample {
            triage_sample: text.clone(),
        });
        page.turns.push(Turn {
            output: None,
            question: String::new(),
            attachment: Some(Attachment::RecentReply {
                recent_reply: text.clone(),
            }),
            reply: Reply {
                text: (1..=10).map(|n| format!("[vmstat:stdout:{n}]")).collect(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        });
        assert!(page.citations(&original).is_empty());
        page.turns[0].attachment = page.attachment.take();
        assert_eq!(page.citations(&original).len(), 8);
        assert!(page.citations(&report()).is_empty());
    }
}
