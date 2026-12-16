//! Navigation for reviewed single-trace timing rows. The analysis keeps
//! only the displayed page and a weak link to its applied local summary.
use super::*;
use std::{collections::BTreeMap, sync::Weak};
use w11term::syscall_trace::{Summary, SummarySort};

#[derive(Clone)]
pub(super) struct Source {
    summary: Weak<Summary>,
    sort: SummarySort,
    rows: BTreeMap<usize, Arc<str>>,
}

fn row(line: &str) -> Option<(usize, &str)> {
    let (rank, fields) = line.strip_prefix("[syscall:")?.split_once("] ")?;
    Some((citations::number(rank)?, fields))
}

impl Source {
    pub(super) fn new(summary: Weak<Summary>, sort: SummarySort, text: &str) -> Self {
        let rows = text
            .lines()
            .filter_map(row)
            .map(|(rank, fields)| (rank, Arc::from(fields)))
            .collect();
        Self {
            summary,
            sort,
            rows,
        }
    }

    pub(super) fn retain_reviewed(&mut self, text: &str) {
        let mut kept = BTreeMap::new();
        for (rank, fields) in text.split(['\r', '\n']).filter_map(row) {
            // A repeated heading is ambiguous even if one copy is intact.
            if let Some(expected) = self.rows.remove(&rank)
                && fields == expected.as_ref()
            {
                kept.insert(rank, expected);
            } else {
                kept.remove(&rank);
            }
        }
        self.rows = kept;
    }

    fn cited(&self, answer: &str) -> Vec<(usize, String)> {
        let mut available = self.rows.clone();
        answer
            .split("[syscall:")
            .skip(1)
            .filter_map(|part| citations::number(clip(part, 22).split_once(']')?.0))
            .filter_map(|rank| {
                let fields = available.remove(&rank)?;
                let (name, _) = fields.split_once(" · ")?;
                Some((rank, format!("syscall timing {rank} · {name}")))
            })
            .take(8)
            .collect()
    }

    fn reviewed_rank(&self, syscall: &str) -> Option<usize> {
        self.rows
            .iter()
            .find_map(|(&rank, fields)| (fields.split_once(" · ")?.0 == syscall).then_some(rank))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    tab: TabId,
    source: TabId,
    sequence: u64,
    turns: usize,
    rank: usize,
}

impl PageState {
    pub(super) fn timing_citations(
        &self,
        tab: TabId,
        app: &TerminalApp,
    ) -> Vec<(Citation, String)> {
        let (Some(source), Some(link), Some(last)) =
            (self.source_tab, &self.timing_source, self.turns.last())
        else {
            return Vec::new();
        };
        if self.task != Some(Task::SyscallSummary)
            || !self.conversation_visible()
            || !app.timing_review_live(source, &link.summary)
        {
            return Vec::new();
        }
        link.cited(&last.reply.text)
            .into_iter()
            .map(|(rank, label)| {
                (
                    Citation {
                        tab,
                        source,
                        sequence: self.sequence,
                        turns: self.turns.len(),
                        rank,
                    },
                    label,
                )
            })
            .collect()
    }
}

impl TerminalApp {
    pub(super) fn inspect_timing_citation(
        &mut self,
        target: Citation,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() == Some(target.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page
                .timing_citations(target.tab, self)
                .iter()
                .any(|(citation, _)| *citation == target)
            && let Some(link) = &page.timing_source
        {
            let summary = link.summary.clone();
            self.reveal_timing_row(target.source, &summary, link.sort, target.rank, ctx);
        }
    }
}

#[derive(Clone)]
pub struct Target {
    analysis: TabId,
    source: TabId,
    sequence: u64,
    turns: usize,
    rank: usize,
    revision: Arc<()>,
    selected: usize,
}

impl TerminalApp {
    fn slow_calls_target(&self, source: TabId) -> Option<Target> {
        if self.tabs.active_id() != Some(source) {
            return None;
        }
        self.tabs.entries().iter().find_map(|tab| {
            let Page::OpenRouter(page) = &tab.value.page else {
                return None;
            };
            if page.task != Some(Task::SyscallSummary)
                || page.source_tab != Some(source)
                || !page.conversation_visible()
                || !page.can_attach()
            {
                return None;
            }
            let link = page.timing_source.as_ref()?;
            let (syscall, revision, selected) = self.slow_calls_selection(source, &link.summary)?;
            Some(Target {
                analysis: tab.id,
                source,
                sequence: page.sequence,
                turns: page.turns.len(),
                rank: link.reviewed_rank(syscall)?,
                revision,
                selected,
            })
        })
    }

    pub(super) fn slow_calls_button(&self, source: TabId, ctx: &ViewContext<Self>) -> Option<View> {
        let target = self.slow_calls_target(source)?;
        Some(Button::new()
            .on_click(ctx.callback(move |_| message(Action::AttachSlowCalls(target.clone()))))
            .content("Attach slow calls to follow-up")
            .tooltip_with(title_tools::below("Review timings and outcomes on this page. Raw calls, paths and process IDs stay local.")))
    }

    pub(super) fn attach_slow_calls(&mut self, target: &Target, ctx: &ComponentContext<Self>) {
        // A page revision changes on paging or reopening, even if the new
        // list happens to have the same syscall and selected index.
        if let Some(now) = self.slow_calls_target(target.source)
            && now.analysis == target.analysis
            && now.sequence == target.sequence
            && now.turns == target.turns
            && now.rank == target.rank
            && Arc::ptr_eq(&now.revision, &target.revision)
            && now.selected == target.selected
            && let Some(syscall_samples) = self.slow_calls_excerpt(target.source, target.rank)
            && let Some(page) = self.openrouter_page(target.analysis)
        {
            page.stage_excerpt(Attachment::SyscallSamples { syscall_samples });
            self.tabs.select(target.analysis);
            self.sync_selection(ctx);
            self.activate(ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unique_unchanged_rows_can_resolve_once_in_answer_order() {
        let original = "[syscall:49] poll · 3 calls\n[syscall:50] read · 4 calls\n[syscall:51] close · 1 calls\n[syscall:52] open · 5 calls\n[syscall:53] write · 3 calls";
        let mut source = Source::new(Weak::new(), SummarySort::Calls, original);
        source.retain_reviewed(concat!(
            "[syscall:49] poll · 3 calls\r\n",
            "[syscall:50] read · 1 calls\r",
            "[syscall:52] open · 5 calls\n[syscall:52] open · 5 calls\n",
            "[syscall:53] write · 3 calls\n[syscall:54] forged · 1 calls"
        ));
        let answer = "[syscall:50] [syscall:51] [syscall:52] [syscall:54] [syscall:049] [syscall:53] [syscall:53] [syscall:49] [syscall:53:1]";
        assert_eq!(source.reviewed_rank("poll"), Some(49));
        for name in ["read", "close", "open", "forged", "pol"] {
            assert_eq!(source.reviewed_rank(name), None);
        }
        assert_eq!(
            source.cited(answer),
            vec![
                (53, "syscall timing 53 · write".into()),
                (49, "syscall timing 49 · poll".into())
            ]
        );
        assert!(
            source
                .cited("[syscall:049] [syscall:+49] [syscall:49:2] [syscall:49")
                .is_empty()
        );
    }
}
