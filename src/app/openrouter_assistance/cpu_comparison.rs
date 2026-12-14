//! References belong to the exact local ranking used to prepare the request.
//! Store numeric metric lines and weak references only, never symbol names.
use super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Weak,
};
mod extra;
pub(super) use extra::Extra;
pub(in crate::app) use extra::Selection;
pub use extra::Target;
use w11term::cpu_profile::{CallPathComparison, Comparison, SymbolComparison};

#[derive(Clone)]
pub(in crate::app) enum Ranking {
    Stack(Weak<Comparison>),
    Symbol(Weak<SymbolComparison>),
    Caller(Weak<CallPathComparison>),
}

impl Ranking {
    fn name(&self) -> &'static str {
        match self {
            Self::Stack(_) => "stack",
            Self::Symbol(_) => "symbol",
            Self::Caller(_) => "caller",
        }
    }
}

#[derive(Clone)]
pub(in crate::app) struct Source {
    pub(in crate::app) ranking: Ranking,
    rows: BTreeMap<usize, String>,
    included: BTreeSet<usize>,
    model: Weak<Comparison>,
    original: [u8; 32],
    withhold_names: bool,
    last_extra: usize,
}

impl Source {
    pub(in crate::app) fn new(ranking: Ranking) -> Self {
        Self {
            ranking,
            rows: BTreeMap::new(),
            included: BTreeSet::new(),
            model: Weak::new(),
            original: [0; 32],
            withhold_names: false,
            last_extra: 0,
        }
    }

    // The renderer just appended the last metric line for this row. Keep
    // its generated text to avoid reparsing untrusted frame names as links.
    pub(in crate::app) fn tag(&mut self, preview: &mut String, index: usize) {
        let Some(line) = preview
            .strip_suffix('\n')
            .and_then(|text| text.rsplit('\n').next())
        else {
            return;
        };
        let number = index + 1;
        let suffix = format!(" · [{}:{number}]", self.ranking.name());
        self.rows.insert(number, format!("{line}{suffix}"));
        preview.pop();
        let _ = writeln!(preview, "{suffix}");
    }

    pub(super) fn retain_reviewed(&mut self, evidence: &str) {
        self.withhold_names |= extra::fingerprint(evidence) != self.original;
        self.included.extend(self.rows.keys().copied());
        let kind = self.ranking.name();
        self.rows.retain(|number, expected| {
            let suffix = format!(" · [{kind}:{number}]");
            let mut lines = evidence
                .split(['\n', '\r'])
                .filter(|line| line.ends_with(&suffix));
            lines.next() == Some(expected.as_str()) && lines.next().is_none()
        });
    }

    fn cited(&self, reply: &str) -> Vec<usize> {
        let mut seen = std::collections::BTreeSet::new();
        reply
            .split('[')
            .skip(1)
            .filter_map(|text| {
                let (kind, number) = clip(text, 32).split_once(']')?.0.split_once(':')?;
                (kind == self.ranking.name()).then_some(())?;
                citations::number(number)
            })
            .filter(|number| self.rows.contains_key(number) && seen.insert(*number))
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    tab: TabId,
    sequence: u64,
    turns: usize,
    kind: &'static str,
    number: usize,
    extra: bool,
}

impl Citation {
    pub(super) fn label(self) -> String {
        if self.extra {
            format!("attached CPU {} {}", self.kind, self.number)
        } else {
            format!("CPU {} {}", self.kind, self.number)
        }
    }
}

impl PageState {
    pub(super) fn cpu_change_citations(&self, tab: TabId, app: &TerminalApp) -> Vec<Citation> {
        if self.task != Some(Task::CpuComparison) || !self.conversation_visible() {
            return Vec::new();
        }
        let (Some(source), Some(last)) = (&self.cpu_comparison, self.turns.last()) else {
            return Vec::new();
        };
        let answer = &last.reply.text;
        let mut matches = source
            .cited(answer)
            .into_iter()
            .filter(|&number| {
                app.flame_graph
                    .has_reviewed_change(&source.ranking, number - 1)
            })
            .map(|number| Citation {
                tab,
                sequence: self.sequence,
                turns: self.turns.len(),
                kind: source.ranking.name(),
                number,
                extra: false,
            })
            .collect::<Vec<_>>();
        for attachment in self.cpu_extras() {
            if attachment.approved
                && answer.contains(&format!("[cpu-extra:{}]", attachment.number))
                && app
                    .flame_graph
                    .has_reviewed_change(&attachment.selection.ranking, attachment.selection.index)
            {
                matches.push(Citation {
                    tab,
                    sequence: self.sequence,
                    turns: self.turns.len(),
                    kind: attachment.selection.ranking.name(),
                    number: attachment.number,
                    extra: true,
                });
            }
        }
        matches.sort_by_cached_key(|item| {
            let tag = if item.extra { "cpu-extra" } else { item.kind };
            answer.find(&format!("[{tag}:{}]", item.number))
        });
        matches.truncate(8);
        matches
    }
}

impl TerminalApp {
    pub(super) fn inspect_cpu_change(&mut self, target: Citation) {
        if self.tabs.active_id() == Some(target.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page
                .cpu_change_citations(target.tab, self)
                .contains(&target)
            && let Some(source) = &page.cpu_comparison
        {
            if target.extra {
                if let Some(extra) = page
                    .cpu_extras()
                    .find(|extra| extra.number == target.number)
                {
                    self.flame_graph
                        .inspect_reviewed_change(&extra.selection.ranking, extra.selection.index);
                }
            } else {
                self.flame_graph
                    .inspect_reviewed_change(&source.ranking, target.number - 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_unique_reviewed_metrics_can_supply_links() {
        let mut source = Source::new(Ranking::Stack(Weak::new()));
        let mut text = String::new();
        for index in 0..4 {
            text.push_str("untrusted [stack:5]\nBefore 123 · After 44\n");
            source.tag(&mut text, index);
        }
        let evidence = format!(
            "{}Before 123 · After 44 · [stack:2]\nBefore 123 · After 44 · [stack:5]",
            text.replace("untrusted", "[redacted]")
                .replace(" · [stack:3]", "")
                .replace("44 · [stack:4]", "99 · [stack:4]")
        );
        source.retain_reviewed(&evidence);
        assert_eq!(source.cited("[stack:1] [caller:1] [symbol:1] [stack:1] [stack:2] [stack:3] [stack:4] [stack:5] [stack:01] [stack:0]"),[1]);
    }
}
