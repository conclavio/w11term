//! A sample number identifies a scheduled slot in one open memory recording.
//! Keep fingerprints of the generated rows, never copies of withheld readings.
use super::*;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Weak};
use w11term::ssh::health::{
    HISTORY_INTERVAL,
    process_memory::{analysis::snapshot, report::Report},
};

#[derive(Clone)]
pub(super) struct Source {
    visit: Weak<()>,
    initial: usize,
    rows: BTreeMap<usize, [u8; 32]>,
}

fn tag(text: &str) -> Option<usize> {
    citations::number(clip(text, 21).split_once(']')?.0)
}

fn rows(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split(['\r', '\n'])
        .filter_map(|line| Some((tag(line.strip_prefix("[sample:")?)?, line)))
}

impl Source {
    pub(super) fn new(visit: Weak<()>, initial: usize, text: &str) -> Self {
        Self {
            visit,
            initial,
            rows: rows(text)
                .map(|(n, line)| (n, Sha256::digest(line).into()))
                .collect(),
        }
    }

    pub(super) fn retain_reviewed(&mut self, approved: &str) {
        let mut seen = std::collections::BTreeSet::new();
        for (n, line) in rows(approved) {
            if let Some(hash) = self.rows.get(&n)
                && (!seen.insert(n) || *hash != <[u8; 32]>::from(Sha256::digest(line)))
            {
                self.rows.remove(&n);
            }
        }
        self.rows.retain(|n, _| seen.contains(n));
    }

    fn cited<'a>(&'a self, reply: &'a str) -> impl Iterator<Item = usize> + 'a {
        let mut seen = std::collections::BTreeSet::new();
        reply
            .split("[sample:")
            .skip(1)
            .filter_map(tag)
            .filter(move |n| self.rows.contains_key(n) && seen.insert(*n))
            .take(8)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    tab: TabId,
    sequence: u64,
    turns: usize,
    index: usize,
}

impl Citation {
    pub(super) fn label(self) -> String {
        let seconds = self.index as u64 * HISTORY_INTERVAL.as_secs();
        format!("memory sample {} · +{seconds} s", self.index + 1)
    }
}

impl PageState {
    fn can_share_memory_details(&self, index: usize) -> bool {
        self.task == Some(Task::ProcessMemoryHistory)
            && self.conversation_visible()
            && self.can_attach()
            && !self.prepare_result
            && self.memory_source.as_ref().is_some_and(|source| {
                index != source.initial && source.rows.contains_key(&(index + 1))
            })
            && !self.turns.iter().any(|turn| {
                matches!(turn.output, Some(CapturedOutput::MemorySample(previous)) if previous == index)
            })
    }

    pub(super) fn memory_citations(&self, tab: TabId, app: &TerminalApp) -> Vec<Citation> {
        if self.task != Some(Task::ProcessMemoryHistory) || !self.conversation_visible() {
            return vec![];
        }
        let (Some(source), Some(last)) = (&self.memory_source, self.turns.last()) else {
            return vec![];
        };
        let Some((history, _)) = source
            .visit
            .upgrade()
            .and_then(|visit| app.reviewed_memory_history(&visit))
        else {
            return vec![];
        };
        source
            .cited(&last.reply.text)
            .filter_map(|number| {
                let index = number - 1;
                history.buckets().get(index)?.as_ref()?;
                Some(Citation {
                    tab,
                    sequence: self.sequence,
                    turns: self.turns.len(),
                    index,
                })
            })
            .collect()
    }
}

impl TerminalApp {
    pub(in crate::app) fn review_memory_recording(
        &mut self,
        visit: &Arc<()>,
        selected: usize,
        text: String,
        ctx: &ComponentContext<Self>,
    ) {
        if self.can_start_detached_analysis() {
            self.show_openrouter(
                Task::ProcessMemoryHistory,
                Evidence::Memory(Arc::downgrade(visit), selected, text),
                ctx,
            );
        }
    }

    fn memory_attachment(&self) -> Option<(Citation, &Report)> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        let visit = page.memory_source.as_ref()?.visit.upgrade()?;
        let (history, index) = self.reviewed_memory_history(&visit)?;
        if !page.can_share_memory_details(index) || self.export.pending.is_some() {
            return None;
        }
        let reading = history.buckets().get(index)?.as_ref()?;
        Some((
            Citation {
                tab: self.tabs.active_id()?,
                sequence: page.sequence,
                turns: page.turns.len(),
                index,
            },
            reading,
        ))
    }

    pub(super) fn memory_attachment_button(&self, ctx: &ViewContext<Self>) -> Option<KeyedView> {
        let (target, _) = self.memory_attachment()?;
        let label = format!("Attach {}", target.label());
        Some(KeyedView::new(
            "attach-memory",
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .automation_name(&label)
                .on_click(ctx.callback(move |_| message(Action::AttachMemory(target))))
                .content(label),
        ))
    }

    pub(super) fn attach_memory_sample(&mut self, target: Citation) {
        if let Some((current, report)) = self.memory_attachment()
            && current == target
        {
            let memory_sample = format!(
                "[sample:{}] +{} s · Detailed counters\n{}",
                target.index + 1,
                target.index as u64 * HISTORY_INTERVAL.as_secs(),
                snapshot(&report.memory, false),
            );
            if let Some(page) = self.openrouter_page(target.tab) {
                page.stage_excerpt(Attachment::MemorySample { memory_sample });
                page.staged_output = Some(CapturedOutput::MemorySample(target.index));
            }
        }
    }

    pub(super) fn inspect_memory_citation(&mut self, target: Citation) {
        if self.tabs.active_id() == Some(target.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page.memory_citations(target.tab, self).contains(&target)
            && let Some(visit) = page
                .memory_source
                .as_ref()
                .and_then(|source| source.visit.upgrade())
        {
            self.select_reviewed_memory(&visit, target.index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unique_unchanged_measurements_link_in_reply_order() {
        let original = "[sample:1] +0 s | 0\n+5 s | Missing sample\n[sample:3] +10 s | 100\n[sample:4] +15 s | 200\n[sample:5] +20 s | 300\n[sample:6] +25 s | 400";
        let mut source = Source::new(Weak::new(), 0, original);
        source.retain_reviewed("[sample:1] +0 s | 0\r\n[sample:2] +5 s | 0\r[sample:3] +10 s | 100\n[sample:4] +15 s | 200\n[sample:4] +15 s | 200\n[sample:5] +20 s | [redacted]");
        let reply = "[sample:0] [sample:+1] [sample:01] [sample:2] [sample:3] [sample:4] [sample:5] [sample:6] [sample:3] [sample:1] [sample:18446744073709551616] [sample:1";
        assert_eq!(source.cited(reply).collect::<Vec<_>>(), [3, 1]);
    }

    #[test]
    fn only_unshared_readings_on_the_approved_timeline_can_add_details() {
        let text = "[sample:1] +0 s | 1024\n[sample:2] +5 s | 2048\n[sample:3] +10 s | 4096";
        let mut page = PageState::default();
        page.task = Some(Task::ProcessMemoryHistory);
        page.memory_source = Some(Source::new(Weak::new(), 0, text));
        page.evidence = text.replace("2048", "?");
        let answer = |page: &mut PageState| {
            let (ticket, _) = page.begin("review", false);
            page.finish(
                ticket,
                Ok(Outcome::Reply(Reply {
                    text: "[sample:3]".into(),
                    model: None,
                    truncated: false,
                    usage: None,
                })),
            );
        };
        assert!(!page.can_share_memory_details(2));
        answer(&mut page);
        assert!(!page.can_share_memory_details(0));
        assert!(!page.can_share_memory_details(1));
        assert!(page.can_share_memory_details(2));
        assert!(!page.can_share_memory_details(3));
        let stage = |page: &mut PageState| {
            page.stage_excerpt(Attachment::MemorySample {
                memory_sample: "[redacted]".into(),
            });
            page.staged_output = Some(CapturedOutput::MemorySample(2));
        };
        stage(&mut page);
        assert!(!page.can_share_memory_details(2));
        page.remove_attachment(page.sequence);
        assert!(page.can_share_memory_details(2));
        stage(&mut page);
        answer(&mut page);
        assert!(!page.can_share_memory_details(2));
        page.switch_away();
        page.resume(page.sequence);
        assert!(!page.can_share_memory_details(2));
        page.keep_turns(|i| i == 0);
        assert!(page.can_share_memory_details(2));
    }

    #[test]
    fn completed_review_retains_only_approved_links_across_recent_and_does_not_pin_the_visit() {
        let visit = Arc::new(());
        let text = "[sample:1] +0 s | 1024\n[sample:2] +5 s | 2048";
        let mut page = PageState::default();
        page.task = Some(Task::ProcessMemoryHistory);
        page.memory_source = Some(Source::new(Arc::downgrade(&visit), 0, text));
        page.evidence = text.replace("1024", "?");
        let (ticket, _) = page.begin("review", false);
        page.finish(
            ticket,
            Ok(Outcome::Reply(Reply {
                text: "[sample:1] [sample:2]".into(),
                model: None,
                truncated: false,
                usage: None,
            })),
        );
        page.switch_away();
        assert!(page.memory_source.is_none());
        page.resume(page.sequence);
        let source = page.memory_source.as_ref().unwrap();
        assert_eq!(
            source.cited(&page.turns[0].reply.text).collect::<Vec<_>>(),
            [2]
        );
        assert!(source.visit.ptr_eq(&Arc::downgrade(&visit)));
        drop(visit);
        assert!(source.visit.upgrade().is_none());
    }
}
