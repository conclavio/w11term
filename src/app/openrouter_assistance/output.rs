//! Only offsets belong to the live conversation. Reading original text requires
//! the same pane, connection generation and retained OSC 133 command.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use w11term::events::CommandLink;

mod comparison;
mod resize;
pub(super) use comparison::Comparison;

#[derive(Clone)]
pub(super) struct Source {
    id: u64,
    // Zero is the initial command. Positive numbers label follow-up results.
    ordinal: u32,
    offsets: Arc<BTreeMap<usize, usize>>,
    // Original search hit for rebuilding an untouched command preview only.
    focus: Option<usize>,
}

impl Source {
    pub(super) fn new(id: u64, offsets: BTreeMap<usize, usize>, focus: Option<usize>) -> Self {
        Self {
            id,
            ordinal: 0,
            offsets: Arc::new(offsets),
            focus,
        }
    }

    pub(super) fn result(id: u64, ordinal: u32, excerpt: &mut command_history::Excerpt) -> Self {
        // The u32 label fits in the existing byte budget, even at ten digits.
        excerpt.text = excerpt
            .text
            .replacen("Completed command", &format!("Result {ordinal}"), 1);
        Self {
            ordinal,
            ..Self::new(id, std::mem::take(&mut excerpt.offsets), excerpt.focus)
        }
    }

    // Intersect the original offsets with the approved body once, when the
    // response arrives. Edits to a draft must never activate new links.
    fn retain_reviewed(&mut self, evidence: &str) {
        self.focus = None;
        let label = format!("Result {} · ", self.ordinal);
        let mut labeled = self.ordinal == 0;
        let mut body = false;
        let mut reviewed = BTreeSet::new();
        for line in evidence.split(['\r', '\n']) {
            if line.starts_with(&label) {
                labeled = true;
            } else if labeled
                && (line == "Captured output"
                    || line.starts_with("Filtered output excerpts with original line numbers."))
            {
                body = true;
                reviewed.clear();
            } else if body
                && let Some((prefix, _)) = line.split_once(": ")
                && let Some(number) = citations::number(prefix)
            {
                reviewed.insert(number);
            }
        }
        Arc::make_mut(&mut self.offsets).retain(|n, _| reviewed.contains(n));
    }
}

fn references(answer: &str) -> impl Iterator<Item = (u32, usize)> + '_ {
    answer.split('[').skip(1).filter_map(|part| {
        let token = clip(part, 40).split_once(']')?.0;
        if let Some(row) = token.strip_prefix("output:") {
            return Some((0, citations::number(row)?));
        }
        let (result, row) = token.strip_prefix("result:")?.split_once(':')?;
        Some((
            citations::number(result)?.try_into().ok()?,
            citations::number(row)?,
        ))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Command(u32),
    Comparison(comparison::Side),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    tab: TabId,
    sequence: u64,
    turns: usize,
    pane: u64,
    link: CommandLink,
    kind: Kind,
    number: usize,
    offset: usize,
}

impl PageState {
    pub(super) fn next_result(&self) -> Option<u32> {
        let mut next = self.last_result.checked_add(1)?;
        if self.linked.is_none() {
            return Some(next);
        }
        // A saved conversation has no live offsets. Never give one of its
        // old labels or citations a new meaning on a different machine.
        let mut taken = BTreeSet::new();
        for turn in &self.turns {
            if let Some(Attachment::Command(body)) = &turn.attachment {
                for line in body.lines() {
                    if let Some((number, _)) = line
                        .strip_prefix("Result ")
                        .and_then(|s| s.split_once(" · "))
                        && let Ok(n) = number.parse::<u32>()
                    {
                        taken.insert(n);
                    }
                }
            }
            taken.extend(references(&turn.reply.text).map(|(n, _)| n));
        }
        while taken.contains(&next) {
            next = next.checked_add(1)?;
        }
        Some(next)
    }

    pub(super) fn commit_output(&mut self) -> Option<CapturedOutput> {
        if self.turns.is_empty() {
            if let Some(source) = &mut self.cpu_source {
                source.retain_reviewed(&self.evidence);
            }
            if let Some(source) = &mut self.memory_source {
                source.retain_reviewed(&self.evidence);
            }
            if let Some(source) = &mut self.storage_source {
                source.retain_reviewed(&self.evidence);
            }
            if let Some(source) = &mut self.interval_source {
                source.retain_reviewed(&self.evidence);
            }
            if let Some(source) = &mut self.packet_source {
                source.retain_reviewed(&self.evidence);
            }
            if let Some(source) = &mut self.watch_source {
                source.retain_reviewed(&self.evidence);
            }
            if let Some(source) = &mut self.triage_changes {
                source.retain_reviewed(&self.evidence);
            }
            if let Some(table) = &mut self.report_table {
                table.approve(&self.evidence);
            }
            if let Some(source) = &mut self.cpu_comparison {
                source.retain_reviewed(&self.evidence);
            }
            if let Some(source) = &mut self.compared_logs {
                source.retain_reviewed(&self.evidence);
            }
            if let Some(source) = &mut self.log_timeline {
                source.retain_reviewed(&self.evidence);
            }
            if let Some(source) = &mut self.syscall_source {
                source.retain_reviewed(&self.evidence);
            }
            if let Some(source) = &mut self.timing_source {
                source.retain_reviewed(&self.evidence);
            }
            if let Some(source) = &mut self.output_source {
                source.retain_reviewed(&self.evidence);
            }
            if let Some(comparison) = &mut self.comparison {
                Arc::make_mut(comparison).retain_reviewed(&self.evidence);
            }
        }
        let mut source = self.staged_output.take()?;
        match (&mut source, self.attachment.as_ref()?) {
            (CapturedOutput::Command(source), Attachment::Command(text)) => {
                // Later answers can still mention discarded results.
                self.last_result = source.ordinal;
                source.retain_reviewed(text);
            }
            (CapturedOutput::PacketRange(reading), Attachment::PacketRange { packet_range }) => {
                reading.approve(packet_range);
            }
            (CapturedOutput::WatchPoint(extra), Attachment::WatchPoint { watch_point }) => {
                self.watch_source
                    .as_mut()?
                    .aliases
                    .approve(extra, watch_point);
            }
            (CapturedOutput::TriageChange(extra), Attachment::TriageChange { triage_change }) => {
                self.triage_changes.as_mut()?.approve(extra, triage_change);
            }
            (CapturedOutput::TriageTable(table), Attachment::TriageSample { triage_sample }) => {
                table.approve(triage_sample);
            }
            (CapturedOutput::CpuChange(extra), Attachment::CpuChange { cpu_change }) => {
                self.cpu_comparison.as_mut()?.approve(extra, cpu_change);
            }
            (CapturedOutput::LogChange(source), Attachment::LogChange { log_change }) => {
                source.retain_reviewed(log_change);
            }
            (
                CapturedOutput::TimelineEvent(source),
                Attachment::TimelineEvent { timeline_event },
            ) => {
                source.retain_reviewed(timeline_event);
            }
            (CapturedOutput::Syscall(source), Attachment::SyscallPair { syscall_pair }) => {
                source.retain_reviewed(syscall_pair);
            }
            (CapturedOutput::MemorySample(_), Attachment::MemorySample { .. }) => {}
            (CapturedOutput::Interval(source), Attachment::HealthInterval { health_interval }) => {
                source.retain_reviewed(health_interval)
            }
            (CapturedOutput::HealthLog(source), Attachment::HealthLog { health_log }) => {
                source.retain_reviewed(health_log)
            }
            (CapturedOutput::ReaderLine(_), Attachment::LogEntry { .. }) => {}
            (CapturedOutput::Cpu(rows), Attachment::CpuProfile { cpu_profile }) => {
                self.cpu_source.as_mut()?.approve(rows, cpu_profile);
            }
            _ => return None,
        }
        Some(source)
    }

    fn cited_rows(&self, answer: &str) -> impl Iterator<Item = (&Source, usize, usize)> {
        let initial = self
            .output_source
            .iter()
            .filter(|_| self.task == Some(Task::CommandOutput));
        let results = self
            .turns
            .iter()
            .filter_map(|turn| match turn.output.as_ref()? {
                CapturedOutput::Command(source) => Some(source),
                CapturedOutput::Interval(_)
                | CapturedOutput::MemorySample(_)
                | CapturedOutput::Syscall(_)
                | CapturedOutput::LogChange(_)
                | CapturedOutput::TimelineEvent(_)
                | CapturedOutput::CpuChange(_)
                | CapturedOutput::TriageChange(_)
                | CapturedOutput::TriageTable(_)
                | CapturedOutput::PacketRange(_)
                | CapturedOutput::WatchPoint(_)
                | CapturedOutput::Cpu(_)
                | CapturedOutput::ReaderLine(_)
                | CapturedOutput::HealthLog(_) => None,
            });
        let sources = initial
            .chain(results)
            .map(|s| (s.ordinal, s))
            .collect::<BTreeMap<_, _>>();
        let mut seen = BTreeSet::new();
        references(answer).filter_map(move |(ordinal, number)| {
            let source = *sources.get(&ordinal)?;
            let offset = *source.offsets.get(&number)?;
            seen.insert((ordinal, number))
                .then_some((source, number, offset))
        })
    }

    pub(super) fn output_citations(&self, tab: TabId, app: &TerminalApp) -> Vec<Target> {
        let Some(last) = self.turns.last().filter(|_| self.conversation_visible()) else {
            return Vec::new();
        };
        if self.task == Some(Task::CommandComparison)
            && let Some(comparison) = &self.comparison
        {
            return comparison.targets(self, tab, app, &last.reply.text);
        }
        let Some((pane, generation)) = self.terminal() else {
            return Vec::new();
        };
        if !last.reply.text.contains("[output:") && !last.reply.text.contains("[result:") {
            return Vec::new();
        }
        let Some((_, frame)) = app.analysis_source(pane, generation) else {
            return Vec::new();
        };
        self.cited_rows(&last.reply.text)
            .filter_map(|(source, number, offset)| {
                let link = CommandLink {
                    generation,
                    id: source.id,
                };
                frame.has_command(link).then_some(Target {
                    tab,
                    sequence: self.sequence,
                    turns: self.turns.len(),
                    pane,
                    link,
                    kind: Kind::Command(source.ordinal),
                    number,
                    offset,
                })
            })
            .take(8)
            .collect()
    }
}

impl TerminalApp {
    pub(super) fn inspect_command_citation(&mut self, target: Target) {
        if self.tabs.active_id() == Some(target.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page.output_citations(target.tab, self).contains(&target)
            && let Some(page) = self.openrouter_page(target.tab)
        {
            page.output_focus = (page.output_focus != Some(target)).then_some(target);
        }
    }
}

// Command history counts CR, LF and CRLF. A comparison counts LF and
// CRLF only. Start at the original offset to avoid rescanning the capture.
fn nearby(text: &str, number: usize, offset: usize, lf_only: bool) -> Vec<(usize, String)> {
    let Some(prefix) = text.get(..offset) else {
        return vec![];
    };
    let separator = |ch| ch == '\n' || (!lf_only && ch == '\r');
    let mut start = prefix.rfind(separator).map_or(0, |i| i + 1);
    let mut first = number;
    for _ in 0..2 {
        if start == 0 || first <= 1 {
            break;
        }
        let end = start
            - if !lf_only && text[..start].ends_with("\r\n") {
                2
            } else {
                1
            };
        start = text[..end].rfind(separator).map_or(0, |i| i + 1);
        first -= 1;
    }
    let mut rows = Vec::new();
    for n in first..=number.saturating_add(2) {
        let rest = &text[start..];
        let end = rest.find(separator).unwrap_or(rest.len());
        let focus = (n == number).then(|| offset - start);
        let mut line = &rest[..end];
        if lf_only && end < rest.len() {
            line = line.strip_suffix('\r').unwrap_or(line);
        }
        let line = log_text::preview(line.into(), focus);
        rows.push((n, w11term::diagnostic_text::approval_multiline_text(&line)));
        if end == rest.len() {
            break;
        }
        start += end
            + if rest[end..].starts_with("\r\n") {
                2
            } else {
                1
            };
        if start == text.len() {
            break;
        }
    }
    rows
}

impl Target {
    pub(super) fn label(self) -> String {
        match self.kind {
            Kind::Command(0) => format!("output line {}", self.number),
            Kind::Command(n) => format!("result {n} · line {}", self.number),
            Kind::Comparison(side) => format!("{} line {}", side.name(), self.number),
        }
    }

    pub(super) fn view(self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let Some((_, frame)) = app.analysis_source(self.pane, self.link.generation) else {
            return View::empty();
        };
        let Some(text) = frame
            .command_for_link(self.link)
            .and_then(|entry| entry.output.as_deref().ok())
        else {
            return View::empty();
        };
        let rows = log_text::numbered_view(
            "Original command output",
            "openrouter-original-output",
            nearby(
                text,
                self.number,
                self.offset,
                matches!(self.kind, Kind::Comparison(_)),
            )
            .into_iter()
            .map(|(n, text)| (n - 1, text)),
            Some(self.number - 1),
        )
        .text_wrapping(TextWrapping::Wrap);
        Border::new()
            .padding(12.0)
            .background(Color::rgb(35, 37, 41))
            .content(
                StackPanel::new().spacing(6.0).children((
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .children((
                            TextBlock::new()
                                .text(if self.kind == Kind::Command(0) {
                                    format!("Original output · line {}", self.number)
                                } else {
                                    format!("Original {}", self.label())
                                })
                                .vertical_alignment(VerticalAlignment::Center),
                            title_tools::button("Hide original output")
                                .grid_column(1)
                                .on_click(
                                    ctx.callback(move |_| message(Action::InspectOutput(self))),
                                )
                                .content(FontIcon::new().glyph("\u{e8bb}")),
                        )),
                    ScrollViewer::new().max_height(240.0).content(rows),
                )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_only_exist_for_supplied_rows_left_in_the_reviewed_body() {
        let mut page = PageState::default();
        page.task = Some(Task::CommandOutput);
        page.output_source = Some(Source::new(
            40,
            BTreeMap::from([(2, 30), (4, 51), (5, 88)]),
            None,
        ));
        page.evidence =
            "Command line (quoted)\r2: shell\rCaptured output\r3: extra\r4: [redacted]\r5: ok"
                .into();
        finish(&mut page);
        assert_eq!(
            linked(
                &page,
                "[output:2] [output:3] [output:05] [output:5] [output:4] [output:5] [log:2] [output:4"
            ),
            [(40, 5, 88), (40, 4, 51)]
        );
    }

    fn finish(page: &mut PageState) {
        let (ticket, _) = page.begin("waiting", false);
        page.finish(
            ticket,
            Ok(Outcome::Reply(Reply {
                text: "answer".into(),
                model: None,
                truncated: false,
                usage: None,
            })),
        );
    }

    fn stage(page: &mut PageState, id: u64) {
        let mut excerpt = command_history::Excerpt {
            text: "Completed command · exit 0\nCaptured output\n1: ok\n2: [redacted]".into(),
            offsets: BTreeMap::from([(1, 0), (2, 3)]),
            focus: None,
        };
        page.staged_output = Some(CapturedOutput::Command(Source::result(
            id,
            page.last_result + 1,
            &mut excerpt,
        )));
        page.attachment = Some(Attachment::Command(excerpt.text));
    }

    fn linked(page: &PageState, text: &str) -> Vec<(u64, usize, usize)> {
        page.cited_rows(text)
            .map(|(s, n, offset)| (s.id, n, offset))
            .collect()
    }

    #[test]
    fn resizing_attached_results_preserves_the_search_hit_and_updates_reviewed_citations() {
        let mut page = PageState::default();
        page.task = Some(Task::Viewport);
        finish(&mut page);
        let start = "early\n".repeat(2200);
        let hit = start.len();
        let entry = wezterm_term::CompletedCommand {
            id: 8,
            start_token: None,
            finished_at: std::time::Instant::now(),
            timing: Default::default(),
            command: Some("check --path 雪".into()),
            reported_directory: None,
            output: Ok(format!("{start}needle\n{}end", "later\n".repeat(2200))),
            exit_code: Some(7),
        };
        let excerpt = command_history::analysis_excerpt(&entry, Some(hit..hit + 6));
        assert!(page.attach_output(&entry, excerpt));
        assert!(page.change_command(page.sequence, true));
        page.change_input_limit(openrouter::InputLimit::CHOICES[0]);
        page.fit_command_output(Some(&entry));
        assert!(
            page.draft_text()
                .starts_with("Command line (quoted)\rcheck --path 雪\rResult 1 · exit 7")
        );
        assert!(page.draft_text().len() <= page.input_limit.bytes());
        assert!(page.draft_text().contains("2201: needle"));
        assert!(!page.draft_text().contains("1: early\r2: early"));
        assert!(page.draft_text().ends_with("4402: end"));
        page.change_input_limit(openrouter::InputLimit::default());
        page.fit_command_output(Some(&entry));
        assert!(page.draft_text().contains("\r1: early\r2: early"));
        finish(&mut page);
        assert_eq!(
            linked(&page, "[result:1:1] [result:1:2201]"),
            [(8, 1, 0), (8, 2201, hit)]
        );
    }

    #[test]
    fn unavailable_or_different_captures_cannot_replace_a_draft_and_edits_freeze_it() {
        let mut page = PageState::default();
        page.task = Some(Task::CommandOutput);
        page.output_source = Some(Source::new(17, BTreeMap::new(), Some(0)));
        page.evidence = "keep this".into();
        let mut entry = wezterm_term::CompletedCommand {
            id: 18,
            start_token: None,
            finished_at: std::time::Instant::now(),
            timing: Default::default(),
            command: None,
            reported_directory: None,
            output: Ok("private".into()),
            exit_code: Some(0),
        };
        page.fit_command_output(None);
        page.fit_command_output(Some(&entry));
        assert_eq!(page.evidence, "keep this");
        page.freeze_command_preview();
        entry.id = 17;
        page.fit_command_output(Some(&entry));
        assert_eq!(page.evidence, "keep this");
        assert_eq!(page.sequence, 0);
    }

    #[test]
    fn results_follow_retained_exchanges_and_never_reuse_a_dropped_number() {
        let mut page = PageState::default();
        page.task = Some(Task::Viewport);
        finish(&mut page);
        let citations = "[result:2:1] [result:1:2] [result:2:1] [output:1] [result:3:2]";
        stage(&mut page, 71);
        assert!(linked(&page, citations).is_empty());
        page.detach();
        stage(&mut page, 72);
        finish(&mut page);
        stage(&mut page, 73);
        finish(&mut page);
        assert_eq!(linked(&page, citations), [(73, 1, 0), (72, 2, 3)]);
        page.keep_turns(|i| i < 2);
        assert_eq!(linked(&page, citations), [(72, 2, 3)]);
        stage(&mut page, 74);
        assert!(page.draft_text().starts_with("Result 3 · "));
        page.switch_away();
        assert_eq!(page.last_result, 0);
        page.resume(page.sequence);
        assert_eq!(page.last_result, 2);
        assert!(page.draft_text().starts_with("Result 3 · "));
        page.keep_turns(|_| true);
        finish(&mut page);
        assert_eq!(linked(&page, citations), [(72, 2, 3), (74, 2, 3)]);
    }

    #[test]
    fn changed_labels_unknown_rows_and_cancelled_drafts_are_inert() {
        let mut page = PageState::default();
        finish(&mut page);
        stage(&mut page, 75);
        let (ticket, _) = page.begin("waiting", true);
        page.finish(ticket, Err("cancelled".into()));
        assert_eq!(page.last_result, 0);
        assert!(linked(&page, "[result:1:1]").is_empty());
        page.attachment = Some(Attachment::Command(
            "Result 9 · exit 0\nCaptured output\n1: ok".into(),
        ));
        finish(&mut page);
        stage(&mut page, 76);
        page.attachment = Some(Attachment::Command(
            "Result 2 · exit 0\nCaptured output\n2: [redacted]\n3: extra".into(),
        ));
        finish(&mut page);
        assert_eq!(
            linked(
                &page,
                "[result:1:1] [result:2:1] [result:2:3] [result:9:1] [result:0:2] [result:02:2] [result:2:2] [result:2:02] [result:4294967298:2]"
            ),
            [(76, 2, 3)]
        );
    }

    #[test]
    fn local_context_handles_empty_rows_unicode_and_mixed_hard_breaks() {
        let text = "skip\rfirst\r\n\r\n雪 α\nlast\rlater\nskip";
        let rows = nearby(text, 4, text.find('α').unwrap(), false);
        assert_eq!(
            rows,
            [
                (2, "first".into()),
                (3, "".into()),
                (4, "雪 α".into()),
                (5, "last".into()),
                (6, "later".into())
            ]
        );
        assert_eq!(nearby(text, 1, 0, false).len(), 3);
        assert!(nearby(text, 1, text.find('雪').unwrap() + 1, false).is_empty());
        let diff = "雪\r\nA\rB\r\nshared";
        assert_eq!(
            nearby(diff, 2, 5, true),
            [(1, "雪".into()), (2, "A\\rB".into()), (3, "shared".into())]
        );
        let long = format!("{}late hit", "雪".repeat(8000));
        assert!(
            nearby(&long, 1, long.len() - 8, false)[0]
                .1
                .ends_with("late hit")
        );
    }
}
