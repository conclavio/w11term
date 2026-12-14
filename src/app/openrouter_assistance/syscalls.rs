//! Only reviewed change numbers navigate the original open comparison.
//! Never retain trace files, pathnames or raw system calls in the link.
use super::*;
use std::{collections::BTreeMap, sync::Weak};
use w11term::syscall_trace::Comparison;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Reference {
    change: usize,
    pair: Option<usize>,
}

impl Reference {
    fn parse(token: &str) -> Option<Self> {
        let (change, pair) = match token.split_once(':') {
            Some((change, pair)) => (change, Some(citations::number(pair)?)),
            None => (token, None),
        };
        Some(Self {
            change: citations::number(change)?,
            pair,
        })
    }
}

#[derive(Clone, Default)]
pub(in crate::app) struct Source {
    comparison: Weak<Comparison>,
    links: BTreeMap<Reference, usize>,
}

impl Source {
    pub(in crate::app) fn new(comparison: &Arc<Comparison>) -> Self {
        Self {
            comparison: Arc::downgrade(comparison),
            ..Default::default()
        }
    }

    pub(in crate::app) fn tag(&mut self, index: usize, sample: usize, paired: bool) -> String {
        let change = index + 1;
        let pair = paired.then_some(sample + 1);
        self.links.insert(Reference { change, pair }, sample);
        match pair {
            Some(n) => format!("[change:{change}:{n}] "),
            None => format!("[change:{change}] "),
        }
    }

    // Keep a unique row heading after redaction. Edits to paths are fine.
    pub(super) fn retain_reviewed(&mut self, text: &str) {
        let mut counts = BTreeMap::new();
        for line in text.split(['\r', '\n']) {
            if let Some((token, fields)) = line
                .strip_prefix("[change:")
                .and_then(|line| line.split_once("] "))
                && let Some(reference) = Reference::parse(token)
                && self.links.contains_key(&reference)
                && fields
                    .split_once(" · ")
                    .is_some_and(|(kind, call)| !kind.trim().is_empty() && !call.trim().is_empty())
            {
                *counts.entry(reference).or_insert(0usize) += 1;
            }
        }
        self.links
            .retain(|reference, _| counts.get(reference) == Some(&1));
    }

    fn cited(&self, answer: &str) -> Vec<(Reference, usize)> {
        let mut links = self.links.clone();
        answer
            .split("[change:")
            .skip(1)
            .filter_map(|part| Reference::parse(clip(part, 42).split_once(']')?.0))
            .filter_map(|reference| Some((reference, links.remove(&reference)?)))
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    tab: TabId,
    source: TabId,
    sequence: u64,
    turns: usize,
    reference: Reference,
    sample: usize,
}

impl Citation {
    pub(super) fn label(self) -> String {
        let change = self.reference.change;
        match self.reference.pair {
            Some(pair) => format!("syscall change {change} · Pair {pair}"),
            None => format!("syscall change {change}"),
        }
    }
}

impl PageState {
    pub(super) fn syscall_citations(&self, tab: TabId, app: &TerminalApp) -> Vec<Citation> {
        if self.task != Some(Task::SyscallComparison) || !self.conversation_visible() {
            return Vec::new();
        }
        let (Some(source), Some(capture), Some(last)) = (
            self.source_tab,
            self.syscall_source.as_ref(),
            self.turns.last(),
        ) else {
            return Vec::new();
        };
        capture
            .cited(&last.reply.text)
            .into_iter()
            .filter_map(|(reference, sample)| {
                app.reviewed_syscall_page(
                    source,
                    &capture.comparison,
                    reference.change - 1,
                    sample,
                )?;
                Some(Citation {
                    tab,
                    source,
                    sequence: self.sequence,
                    turns: self.turns.len(),
                    reference,
                    sample,
                })
            })
            .take(8)
            .collect()
    }
}

impl TerminalApp {
    pub(super) fn inspect_syscall_citation(
        &mut self,
        citation: Citation,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() == Some(citation.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page
                .syscall_citations(citation.tab, self)
                .contains(&citation)
            && let Some(source) = &page.syscall_source
        {
            let comparison = source.comparison.clone();
            self.show_reviewed_syscall(
                citation.source,
                &comparison,
                citation.reference.change - 1,
                citation.sample,
                ctx,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_tags_survive_resource_redaction_but_ignore_added_removed_or_ambiguous_rows() {
        let mut source = Source::default();
        let paired = source.tag(7, 2, true);
        let row = source.tag(14, 4, false);
        let twice = source.tag(17, 1, false);
        source.tag(8, 0, false);
        source.tag(12, 0, false);
        let text = format!(
            "{paired}Count · read · Resource [hidden]\r{row}Fail · openat\r\n{twice}Diff · echo\n{twice}Diff · other\n[change:9] \n[change:7] Fake · edit"
        );
        source.retain_reviewed(&text);
        let cited=source.cited("[change:8] [change:8:1] [change:7] [change:9] [change:18] [change:13] [change:15] [change:8:3] [change:8:3]");
        assert_eq!(
            cited,
            [
                (
                    Reference {
                        change: 15,
                        pair: None
                    },
                    4
                ),
                (
                    Reference {
                        change: 8,
                        pair: Some(3)
                    },
                    2
                )
            ]
        );
    }

    #[test]
    fn require_canonical_one_based_numbers_and_only_one_optional_pair() {
        for token in [
            "",
            "1:",
            ":9",
            "0",
            "01",
            "+1",
            "3:0",
            "3:04",
            "2:1:2",
            "5: 1",
            "3:18446744073709551616",
        ] {
            assert_eq!(Reference::parse(token), None);
        }
    }
}
