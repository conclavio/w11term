//! Link approved timeline rows to the same in-memory snapshot. Never interpret
//! a model-provided source name or path as a destination.
use super::*;
use std::sync::Weak;
use w11term::ssh::health::log_snapshot::timeline_report::Report;

#[derive(Clone)]
pub(super) struct Source {
    report: Weak<Report>,
    // Keep the pre-edit IDs, never the raw messages. Removing a row from
    // a draft must not offer its unredacted original as a new attachment.
    included: Vec<usize>,
    rows: Vec<(usize, String)>,
}

impl Source {
    // The generated header is separate from message text, whose control
    // characters have already been escaped into one physical line.
    pub(super) fn new(report: &Arc<Report>, evidence: &str) -> Self {
        let rows: Vec<_> = evidence
            .lines()
            .filter_map(|line| {
                let (header, _) = line.split_once(" | ")?;
                let (n, _) = header.strip_prefix("[event:")?.split_once("] Source ")?;
                Some((citations::number(n)?, header.to_owned()))
            })
            .collect();
        Self {
            report: Arc::downgrade(report),
            included: rows.iter().map(|(n, _)| *n).collect(),
            rows,
        }
    }

    pub(super) fn retain_reviewed(&mut self, evidence: &str) {
        self.rows.retain(|(number, header)| {
            let tag = format!("[event:{number}]");
            let mut matching = evidence
                .split(['\n', '\r'])
                .filter(|line| line.starts_with(&tag));
            matching
                .next()
                .and_then(|line| line.strip_prefix(header.as_str()))
                .and_then(|tail| tail.strip_prefix(" | "))
                .is_some_and(|text| !text.trim().is_empty())
                && matching.next().is_none()
        });
    }

    fn cited(&self, reply: &str) -> Vec<usize> {
        let mut remaining: Vec<_> = self.rows.iter().map(|(n, _)| *n).collect();
        reply
            .split("[event:")
            .skip(1)
            .filter_map(|tail| {
                let n = citations::number(clip(tail, 24).split_once(']')?.0)?;
                let i = remaining.iter().position(|item| *item == n)?;
                Some(remaining.swap_remove(i))
            })
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    tab: TabId,
    sequence: u64,
    turns: usize,
    pub(super) number: usize,
}

impl PageState {
    fn reviewed_timeline(&self) -> Option<Source> {
        let mut source = self.log_timeline.clone()?;
        for turn in &self.turns {
            if let Some(CapturedOutput::TimelineEvent(event)) = &turn.output
                && Weak::ptr_eq(&event.report, &source.report)
            {
                source.rows.extend_from_slice(&event.rows);
                source.included.extend(&event.included);
            }
        }
        Some(source)
    }

    pub(super) fn timeline_citations(&self, tab: TabId, app: &TerminalApp) -> Vec<Citation> {
        if self.task != Some(Task::LogTimeline) || !self.conversation_visible() {
            return Vec::new();
        }
        let (Some(source), Some(last)) = (self.reviewed_timeline(), self.turns.last()) else {
            return Vec::new();
        };
        source
            .cited(&last.reply.text)
            .into_iter()
            .filter(|n| app.has_timeline_event(&source.report, *n))
            .map(|number| Citation {
                tab,
                sequence: self.sequence,
                turns: self.turns.len(),
                number,
            })
            .collect()
    }
}

impl TerminalApp {
    pub(in crate::app) fn review_log_timeline(
        &mut self,
        report: &Arc<Report>,
        evidence: String,
        ctx: &ComponentContext<Self>,
    ) {
        if self.can_start_analysis() {
            let source = Source::new(report, &evidence);
            self.show_openrouter(
                Task::LogTimeline,
                Evidence::LogTimeline(source, evidence),
                ctx,
            );
        }
    }

    pub(super) fn inspect_timeline_event(&mut self, citation: Citation) {
        if self.tabs.active_id() == Some(citation.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page
                .timeline_citations(citation.tab, self)
                .contains(&citation)
            && let Some(source) = &page.log_timeline
        {
            let report = source.report.clone();
            self.select_timeline_event(&report, citation.number);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    tab: TabId,
    sequence: u64,
    turns: usize,
    number: usize,
}

impl Target {
    pub(super) fn button(self, ctx: &ViewContext<TerminalApp>) -> KeyedView {
        KeyedView::new(
            "attach-timeline-event",
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(ctx.callback(move |_| message(Action::AttachTimelineEvent(self))))
                .content(format!("Attach timeline event {}", self.number)),
        )
    }
}

impl TerminalApp {
    pub(super) fn timeline_event_target(&self) -> Option<Target> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        if page.task != Some(Task::LogTimeline)
            || !page.conversation_visible()
            || !page.can_attach()
        {
            return None;
        }
        let source = page.reviewed_timeline()?;
        let number = self.selected_timeline_event(&source.report)?;
        if source.included.contains(&number) {
            return None;
        }
        Some(Target {
            tab: self.tabs.active_id()?,
            sequence: page.sequence,
            turns: page.turns.len(),
            number,
        })
    }

    pub(super) fn attach_timeline_event(&mut self, target: Target) {
        if self.timeline_event_target() == Some(target)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && let Some(original) = &page.log_timeline
            && let Some(report) = original.report.upgrade()
            && let Some(timeline_event) =
                self.timeline_event_evidence(&original.report, target.number, &original.included)
            && let Some(page) = self.openrouter_page(target.tab)
        {
            let source = Source::new(&report, &timeline_event);
            page.stage_excerpt(Attachment::TimelineEvent { timeline_event });
            page.staged_output = Some(CapturedOutput::TimelineEvent(source));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_require_unique_reviewed_headers_and_do_not_parse_tokens_inside_messages() {
        let report = Arc::new(
            serde_json::from_value(serde_json::json!({
                "format": "w11term-ssh-log-timeline-v1", "query":"x", "files": [], "match_count":0,
                "failed_files":0,"timeline":[], "next_after_entry": null
            }))
            .unwrap(),
        );
        let initial = concat!(
            "[event:4] Source 2 · Line 8 · +0 ms | message [event:500]\n",
            "[event:6] Source 1 · Line 5 · +50 ms | text\n",
            "[event:7] Source 2 · Line 9 · +100 ms | another\n",
            "[event:8] Source 2 · Line 10 · +150 ms | last"
        );
        let mut source = Source::new(&report, initial);
        let reply = "[event:7] [event:04] [event:500] [event:6] [event:7] [event:8] [event:4]";
        assert_eq!(source.cited(reply), [7, 6, 8, 4]);
        drop(report);
        assert!(source.report.upgrade().is_none());
        let edited = initial
            .replace("message", "[redacted]")
            .replace("Line 5", "Line 6")
            .replace(" | last", " | ")
            .replace('\n', "\r\n")
            + "\r[event:7] Source 2 · Line 9 · +100 ms | duplicate";
        source.retain_reviewed(&edited);
        assert_eq!(source.cited(reply), [4]);
        source.retain_reviewed("no log rows left");
        assert!(source.cited(reply).is_empty());
        assert_eq!(source.included, [4, 6, 7, 8]);
    }

    #[test]
    fn additional_events_follow_the_approved_turns_on_the_current_branch() {
        let mut page = PageState::default();
        page.task = Some(Task::LogTimeline);
        let report = Arc::new(
            serde_json::from_value(serde_json::json!({
                "format": "w11term-ssh-log-timeline-v1", "query":"x", "files": [], "match_count":0,
                "failed_files":0,"timeline":[], "next_after_entry": null
            }))
            .unwrap(),
        );
        page.evidence = "[event:1] Source 1 · Line 2 · +0 ms | first".into();
        page.log_timeline = Some(Source::new(&report, &page.evidence));
        let finish = |page: &mut PageState| {
            let (ticket, _) = page.begin("test", false);
            page.finish(
                ticket,
                Ok(Outcome::Reply(Reply {
                    text: "[event:3] [event:2] [event:1]".into(),
                    model: None,
                    usage: None,
                    truncated: false,
                })),
            );
        };
        finish(&mut page);
        let answer = "[event:3] [event:2] [event:1]";
        for number in [2, 3] {
            let row = format!("[event:{number}] Source 2 · Line {number} · +3 ms | next");
            let source = Source::new(&report, &row);
            let timeline_event = if number == 2 { row } else { "omitted".into() };
            page.stage_excerpt(Attachment::TimelineEvent { timeline_event });
            page.staged_output = Some(CapturedOutput::TimelineEvent(source));
            assert!(!page.reviewed_timeline().unwrap().included.contains(&number));
            finish(&mut page);
        }
        let reviewed = page.reviewed_timeline().unwrap();
        assert_eq!(reviewed.included, [1, 2, 3]);
        assert_eq!(reviewed.cited(answer), [2, 1]);
        page.keep_turns(|index| index == 0);
        let initial = page.reviewed_timeline().unwrap();
        assert_eq!(initial.included, [1]);
        assert_eq!(initial.cited(answer), [1]);
    }
}
