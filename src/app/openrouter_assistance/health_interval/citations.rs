//! Interval references are offsets in a particular frozen window. Never use
//! the model's text as a filename, a source ID or an absolute timestamp.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

mod processes;
pub use processes::ProcessCitation;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    tab: TabId,
    sequence: u64,
    turns: usize,
    age: u64,
    selection: health::IntervalReview,
}

#[derive(Clone)]
pub(in crate::app::openrouter_assistance) struct Source {
    selection: health::IntervalReview,
    offsets: BTreeSet<u64>,
    processes: processes::Rows,
}

impl Source {
    pub(in crate::app::openrouter_assistance) fn new(
        selection: health::IntervalReview,
        text: &str,
    ) -> Self {
        Self {
            selection,
            processes: processes::Rows::from_text(selection, text),
            offsets: text
                .split(['\r', '\n'])
                .filter_map(reviewed_offset)
                .collect(),
        }
    }

    // A user can edit or redact an excerpt. Only offsets in both the original
    // capture and the approved body can point back into this history.
    pub(in crate::app::openrouter_assistance) fn retain_reviewed(&mut self, text: &str) {
        let approved = Self::new(self.selection, text);
        self.offsets.retain(|age| approved.offsets.contains(age));
        self.processes.retain_reviewed(&approved.processes);
    }
}

fn seconds(token: &str) -> Option<u64> {
    if token == "0" {
        return Some(0);
    }
    if token.starts_with('0') || !token.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    token.parse().ok()
}

fn reviewed_offset(line: &str) -> Option<u64> {
    if let Some(range) = line.strip_prefix("Range · ") {
        let (heading, values) = range.split_once("] · ")?;
        let (_, token) = heading.rsplit_once(" [interval:")?;
        let age = seconds(token)?;
        return (!values.trim().is_empty()
            && health::review_offset(age).strip_suffix(']') == Some(heading))
        .then_some(age);
    }
    let value = [
        "Selected · ",
        "Before · Pinned baseline · ",
        "After · Selected · ",
    ]
    .iter()
    .find_map(|prefix| line.strip_prefix(prefix))?;
    let (_, token) = value.strip_suffix(']')?.rsplit_once(" [interval:")?;
    let age = seconds(token)?;
    (health::review_offset(age) == value).then_some(age)
}

impl PageState {
    fn interval_sources(&self) -> impl DoubleEndedIterator<Item = &Source> {
        self.interval_source
            .iter()
            .chain(
                self.turns
                    .iter()
                    .filter_map(|turn| match turn.output.as_ref()? {
                        CapturedOutput::Interval(source) => Some(source),
                        CapturedOutput::Command(_)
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
                    }),
            )
    }

    fn last_reviewed_selection(&self) -> Option<health::IntervalReview> {
        self.turns.last()?;
        // A staged excerpt never redirects the link. If either endpoint was
        // removed, do not silently fall back to an older comparison.
        let source = self.interval_sources().next_back()?;
        let (selected, baseline) = source.selection.offsets();
        (source.offsets.contains(&selected)
            && baseline.is_none_or(|age| source.offsets.contains(&age)))
        .then_some(source.selection)
    }

    pub(in crate::app::openrouter_assistance) fn reviewed_interval(
        &self,
        tab: TabId,
        app: &TerminalApp,
    ) -> Option<Target> {
        if self.task != Some(Task::HealthInterval) || !self.conversation_visible() {
            return None;
        }
        let selection = self.last_reviewed_selection()?;
        let visit = self.health_history.upgrade()?;
        app.health_citation(&visit, selection.offsets().0)?;
        if app.selected_health_interval(&visit) == Some(selection) {
            return None;
        }
        Some(Target {
            tab,
            sequence: self.sequence,
            turns: self.turns.len(),
            selection,
        })
    }

    fn cited_intervals(&self) -> Vec<(u64, health::IntervalReview)> {
        let Some(last) = self.turns.last() else {
            return Vec::new();
        };
        if !last.reply.text.contains("[interval:") {
            return Vec::new();
        }
        // A time may be shared again with different sources. Only completed
        // exchanges count and the newest review of each offset wins.
        let mut reviewed: BTreeMap<_, _> = self
            .interval_sources()
            .flat_map(|source| source.offsets.iter().map(|&age| (age, source.selection)))
            .collect();
        last.reply
            .text
            .split("[interval:")
            .skip(1)
            .filter_map(|part| seconds(clip(part, 21).split_once(']')?.0))
            .filter_map(|age| Some((age, reviewed.remove(&age)?)))
            .collect()
    }

    pub(in crate::app::openrouter_assistance) fn interval_citations(
        &self,
        tab: TabId,
        app: &TerminalApp,
    ) -> Vec<(Citation, String)> {
        if self.task != Some(Task::HealthInterval) || !self.conversation_visible() {
            return Vec::new();
        }
        let Some(visit) = self.health_history.upgrade() else {
            return Vec::new();
        };
        self.cited_intervals()
            .into_iter()
            .filter_map(|(age, selection)| {
                let (_, label) = app.health_citation(&visit, age)?;
                Some((
                    Citation {
                        tab,
                        sequence: self.sequence,
                        turns: self.turns.len(),
                        age,
                        selection,
                    },
                    label,
                ))
            })
            .take(8)
            .collect()
    }
}

impl TerminalApp {
    pub(in crate::app::openrouter_assistance) fn inspect_interval_citation(
        &mut self,
        citation: Citation,
    ) {
        if self.tabs.active_id() == Some(citation.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page
                .interval_citations(citation.tab, self)
                .iter()
                .any(|(item, _)| *item == citation)
            && let Some(visit) = page.health_history.upgrade()
        {
            self.show_health_review(&visit, citation.selection, Some(citation.age));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviewed_range_rows_require_a_canonical_offset_and_readings() {
        assert_eq!(
            reviewed_offset("Range · 15 s before latest [interval:15] · CPU 85%"),
            Some(15)
        );
        assert_eq!(
            reviewed_offset("Range · Latest interval [interval:0] · RX 0 B/s"),
            Some(0)
        );
        for invalid in [
            "Range · 15 s before latest [interval:10] · CPU 85%",
            "Range · 15 s before latest [interval:15] · ",
            "Gap · 15 s before latest [interval:15]",
            "Range · Latest interval [interval:0]",
        ] {
            assert_eq!(reviewed_offset(invalid), None);
        }
    }

    #[test]
    fn only_complete_matching_headings_in_reviewed_intervals_enable_citations() {
        let header = |age| format!("Selected · {}", health::review_offset(age));
        let turn = |attachment, text: &str| Turn {
            output: None,
            question: header(25),
            attachment,
            reply: Reply {
                text: text.to_owned(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        };
        let mut page = PageState::default();
        page.evidence = format!(
            "Before · Pinned baseline · {}\rAfter · {}\r\nSelected · 50 s before latest [interval:5]\n{}",
            health::review_offset(10),
            header(0),
            header(40)
        );
        let first = health::IntervalReview::for_core(0);
        let second = health::IntervalReview::for_core(2);
        page.interval_source = Some(Source::new(first, &page.evidence));
        page.attachment = Some(Attachment::HealthInterval {
            health_interval: header(15),
        });
        page.turns = vec![
            turn(None, &header(30)),
            turn(
                Some(Attachment::RecentReply {
                    recent_reply: header(20),
                }),
                "other",
            ),
            turn(
                Some(Attachment::HealthInterval {
                    health_interval: header(35),
                }),
                "[interval:35] [interval:0] [interval:10] [interval:0] [interval:5] [interval:15] [interval:20] [interval:25] [interval:30] [interval:040] [interval:+40] [interval:40:0] [interval:18446744073709551616] [interval:40",
            ),
        ];
        page.turns.last_mut().unwrap().output =
            Some(CapturedOutput::Interval(Source::new(second, &header(35))));
        assert!(page.cited_intervals() == [(35, second), (0, first), (10, first)]);
        page.turns.last_mut().unwrap().output = None;
        page.interval_source
            .as_mut()
            .unwrap()
            .retain_reviewed("Selected · [redacted] [interval:0]");
        assert!(page.cited_intervals().is_empty());
    }

    fn answer(page: &mut PageState) {
        let (ticket, _) = page.begin("waiting", false);
        page.finish(
            ticket,
            Ok(Outcome::Reply(Reply {
                text: "[interval:15] [interval:0] [interval:10] [interval:25]".into(),
                model: None,
                truncated: false,
                usage: None,
            })),
        );
    }

    #[test]
    fn restore_uses_the_last_completed_selection_even_without_citations() {
        let mut page = PageState::default();
        page.task = Some(Task::HealthInterval);
        let first = health::IntervalReview::for_core(1);
        let second = health::IntervalReview::for_core(2);
        let heading = format!("Selected · {}", health::review_offset(0));
        page.interval_source = Some(Source::new(first, &heading));
        page.evidence = heading.clone();
        assert!(page.last_reviewed_selection().is_none());
        answer(&mut page);
        page.turns.last_mut().unwrap().reply.text = "No references here".into();
        assert!(page.cited_intervals().is_empty());
        assert!(page.last_reviewed_selection() == Some(first));
        page.stage_excerpt(Attachment::HealthInterval {
            health_interval: "Selected · [redacted]".into(),
        });
        page.staged_output = Some(CapturedOutput::Interval(Source::new(second, &heading)));
        assert!(page.last_reviewed_selection() == Some(first));
        answer(&mut page);
        assert!(page.last_reviewed_selection().is_none());
    }

    #[test]
    fn shared_views_follow_only_approved_exchanges_across_edits_resume_and_branching() {
        let mut page = PageState::default();
        let first = health::IntervalReview::for_core(1);
        let second = health::IntervalReview::for_core(2);
        let visit = Arc::new(());
        page.task = Some(Task::HealthInterval);
        page.health_history = Arc::downgrade(&visit);
        let line = |age| format!("Selected · {}", health::review_offset(age));
        page.interval_source = Some(Source::new(first, &format!("{}\n{}", line(0), line(10))));
        // Replace the original ten-second heading with a different valid-looking offset.
        page.evidence = format!("{}\r{}", line(0), line(25));
        answer(&mut page);
        assert!(page.cited_intervals() == [(0, first)]);
        let body = format!("{}\n{}\n{}", line(0), line(15), line(10));
        page.stage_excerpt(Attachment::HealthInterval {
            health_interval: format!("{}\r{}\r{}", line(0), line(15), line(25)),
        });
        page.staged_output = Some(CapturedOutput::Interval(Source::new(second, &body)));
        let (ticket, _) = page.begin("cancel", true);
        page.finish(ticket, Err("cancelled".into()));
        assert!(page.cited_intervals() == [(0, first)]);
        page.switch_away();
        assert!(page.interval_source.is_none() && page.staged_output.is_none());
        page.resume(page.sequence);
        assert!(page.cited_intervals() == [(0, first)]);
        assert!(page.last_reviewed_selection() == Some(first));
        answer(&mut page);
        assert!(page.cited_intervals() == [(15, second), (0, second)]);
        assert!(page.last_reviewed_selection() == Some(second));
        page.keep_turns(|i| i == 0);
        assert!(page.cited_intervals() == [(0, first)]);
        assert!(page.last_reviewed_selection() == Some(first));
        page.resume(page.sequence);
        assert!(page.cited_intervals() == [(15, second), (0, second)]);
        assert!(page.last_reviewed_selection() == Some(second));
        page.keep_turns(|i| i == 1);
        assert!(page.cited_intervals() == [(15, second), (0, second)]);
    }
}
