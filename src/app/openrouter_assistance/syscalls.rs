//! Only reviewed change numbers navigate the original open comparison.
//! Never retain trace files, pathnames or raw system calls in the link.
use super::*;
use std::{collections::BTreeMap, sync::Weak};
use w11term::syscall_trace::Comparison;

mod aliases;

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
    aliases: Option<Arc<aliases::Aliases>>,
}

impl Source {
    pub(in crate::app) fn new(comparison: &Arc<Comparison>, use_aliases: bool) -> Self {
        Self {
            comparison: Arc::downgrade(comparison),
            aliases: use_aliases.then(Arc::default),
            ..Default::default()
        }
    }

    pub(in crate::app) fn attachment(&self, comparison: &Arc<Comparison>) -> Option<Self> {
        Weak::ptr_eq(&self.comparison, &Arc::downgrade(comparison)).then(|| Self {
            aliases: self.aliases.clone(),
            ..Self::new(comparison, false)
        })
    }

    pub(in crate::app) fn aliased_identity(
        &mut self,
        comparison: &Comparison,
        index: usize,
    ) -> Option<String> {
        let aliases = Arc::make_mut(self.aliases.as_mut()?);
        Some(aliases.identity(comparison, index))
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
    fn reviewed_syscalls(&self) -> Option<Source> {
        let mut capture = self.syscall_source.clone()?;
        for turn in &self.turns {
            if let Some(CapturedOutput::Syscall(source)) = &turn.output
                && Weak::ptr_eq(&source.comparison, &capture.comparison)
            {
                capture.links.extend(&source.links);
                capture.aliases.clone_from(&source.aliases);
            }
        }
        Some(capture)
    }

    pub(super) fn syscall_citations(&self, tab: TabId, app: &TerminalApp) -> Vec<Citation> {
        if self.task != Some(Task::SyscallComparison) || !self.conversation_visible() {
            return Vec::new();
        }
        let (Some(source), Some(capture), Some(last)) =
            (self.source_tab, self.reviewed_syscalls(), self.turns.last())
        else {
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    analysis: TabId,
    source: TabId,
    sequence: u64,
    turns: usize,
    index: usize,
    sample: usize,
}

impl TerminalApp {
    fn syscall_follow_up(&self, source: TabId) -> Option<Target> {
        if self.tabs.active_id() != Some(source) {
            return None;
        }
        self.tabs.entries().iter().find_map(|tab| {
            let Page::OpenRouter(page) = &tab.value.page else {
                return None;
            };
            if page.task != Some(Task::SyscallComparison)
                || page.source_tab != Some(source)
                || !page.conversation_visible()
                || !page.can_attach()
            {
                return None;
            }
            let (index, sample) =
                self.selected_syscall_pair(source, &page.syscall_source.as_ref()?.comparison)?;
            Some(Target {
                analysis: tab.id,
                source,
                sequence: page.sequence,
                turns: page.turns.len(),
                index,
                sample,
            })
        })
    }

    pub(in crate::app) fn syscall_attachment_button(
        &self,
        source: TabId,
        ctx: &ViewContext<Self>,
    ) -> Option<View> {
        let target = self.syscall_follow_up(source)?;
        let label = format!(
            "Attach syscall change {} · Pair {} to follow-up",
            target.index + 1,
            target.sample + 1
        );
        Some(
            title_tools::button(&label)
                .on_click(ctx.callback(move |_| message(Action::AttachSyscall(target))))
                .content(
                    FontIcon::new()
                        .glyph("\u{e723}")
                        .tooltip_with(title_tools::below(label)),
                ),
        )
    }

    pub(super) fn attach_syscall_pair(&mut self, target: Target, ctx: &ComponentContext<Self>) {
        if self.syscall_follow_up(target.source) == Some(target)
            && let Some(earlier) = self
                .openrouter_page(target.analysis)
                .and_then(|page| page.reviewed_syscalls())
            && let Some((syscall_pair, source)) =
                self.syscall_pair_attachment(target.source, &earlier)
            && let Some(page) = self.openrouter_page(target.analysis)
        {
            page.stage_excerpt(Attachment::SyscallPair { syscall_pair });
            page.staged_output = Some(CapturedOutput::Syscall(source));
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
    fn attachment_links_follow_completed_turns_and_branch_selection() {
        let mut page = PageState::default();
        page.task = Some(Task::SyscallComparison);
        let mut first = Source::default();
        page.evidence = format!("{}Count · read", first.tag(2, 0, true));
        page.syscall_source = Some(first);
        let finish = |page: &mut PageState| {
            let (ticket, _) = page.begin("test", false);
            page.finish(
                ticket,
                Ok(Outcome::Reply(Reply {
                    text: "[change:3:1] [change:3:2]".into(),
                    model: None,
                    truncated: false,
                    usage: None,
                })),
            );
        };
        finish(&mut page);
        let mut next = Source::default();
        let syscall_pair = format!("{}Count · read", next.tag(2, 1, true));
        page.stage_excerpt(Attachment::SyscallPair { syscall_pair });
        page.staged_output = Some(CapturedOutput::Syscall(next));
        let count = |page: &PageState| page.reviewed_syscalls().unwrap().links.len();
        assert_eq!(count(&page), 1);
        finish(&mut page);
        assert_eq!(count(&page), 2);
        page.keep_turns(|index| index == 0);
        assert_eq!(count(&page), 1);
    }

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
