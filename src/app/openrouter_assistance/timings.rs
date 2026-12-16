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
