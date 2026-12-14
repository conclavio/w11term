//! Only approved references can open the original, still-loaded snapshot.
//! Before and After always refer to the order at review time.
use super::*;
use std::{collections::BTreeSet, sync::Weak};
use w11term::ssh::health::log_snapshot::comparison::Comparison;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Reference {
    side: usize,
    line: usize,
}

impl Reference {
    fn parse(tag: &str) -> Option<Self> {
        let (name, number) = tag.split_once(':')?;
        let side = match name {
            "before" => 0,
            "after" => 1,
            _ => return None,
        };
        Some(Self {
            side,
            line: citations::number(number)?,
        })
    }
}

// A quoted message may contain anything, even a well-formed citation.
// Accept only tokens on the generated count line with a matching side
// and line number. Duplicate references are ambiguous after hand edits.
fn reviewed(text: &str) -> BTreeSet<Reference> {
    let mut unique = BTreeSet::new();
    let mut duplicate = BTreeSet::new();
    for line in text.split(['\n', '\r']) {
        let Some((positions, tags)) = line
            .strip_prefix("Before ")
            .and_then(|s| s.split_once(" · First lines Before "))
            .map(|(_, tail)| tail)
            .or_else(|| line.strip_prefix("Last lines Before "))
            .and_then(|tail| tail.split_once(" · "))
        else {
            continue;
        };
        let Some((left, right)) = positions.split_once(", After ") else {
            continue;
        };
        for token in tags.split_whitespace() {
            if let Some(r) = token
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .and_then(Reference::parse)
                && citations::number([left, right][r.side]) == Some(r.line)
                && !unique.insert(r)
            {
                duplicate.insert(r);
            }
        }
    }
    unique.retain(|r| !duplicate.contains(r));
    unique
}

#[derive(Clone)]
pub(super) struct Source {
    model: Weak<Comparison>,
    sides: [usize; 2],
    links: BTreeSet<Reference>,
}

impl Source {
    pub(super) fn new(model: &Arc<Comparison>, sides: [usize; 2], evidence: &str) -> Self {
        Self {
            model: Arc::downgrade(model),
            sides,
            links: reviewed(evidence),
        }
    }

    pub(super) fn retain_reviewed(&mut self, text: &str) {
        let kept = reviewed(text);
        self.links.retain(|r| kept.contains(r));
    }

    fn cited(&self, reply: &str) -> Vec<Reference> {
        let mut remaining = self.links.clone();
        reply
            .split('[')
            .skip(1)
            .filter_map(|part| Reference::parse(clip(part, 32).split_once(']')?.0))
            .filter(|r| remaining.remove(r))
            .take(8)
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    tab: TabId,
    sequence: u64,
    turns: usize,
    reference: Reference,
}

impl Citation {
    pub(super) fn label(self) -> String {
        let r = self.reference;
        format!(
            "reviewed {} log line {}",
            ["Before", "After"][r.side],
            r.line
        )
    }
}

impl PageState {
    pub(super) fn compared_log_citations(&self, tab: TabId, app: &TerminalApp) -> Vec<Citation> {
        if self.task != Some(Task::LogComparison) || !self.conversation_visible() {
            return Vec::new();
        }
        let (Some(source), Some(last)) = (&self.compared_logs, self.turns.last()) else {
            return Vec::new();
        };
        if !app.has_reviewed_logs(&source.model) {
            return Vec::new();
        }
        source
            .cited(&last.reply.text)
            .into_iter()
            .map(|reference| Citation {
                tab,
                sequence: self.sequence,
                turns: self.turns.len(),
                reference,
            })
            .collect()
    }
}

impl TerminalApp {
    pub(super) fn inspect_compared_log(
        &mut self,
        citation: Citation,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() == Some(citation.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page
                .compared_log_citations(citation.tab, self)
                .contains(&citation)
            && let Some(source) = &page.compared_logs
        {
            let reference = citation.reference;
            let model = source.model.clone();
            let side = source.sides[reference.side];
            self.open_reviewed_log(&model, side, reference.line, ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_messages_keep_distinct_endpoints_without_adding_the_missing_side() {
        let text = "Before 2 · After 0 · First lines Before 9, After — · [before:9]\nLast lines Before 12, After — · [before:12] [after:12]\n\"Last lines Before 42, After — · [before:42]\"";
        assert_eq!(
            reviewed(text),
            BTreeSet::from([
                Reference { side: 0, line: 9 },
                Reference { side: 0, line: 12 }
            ])
        );
    }

    #[test]
    fn comparison_references_are_unique_reviewed_and_side_specific() {
        let row = "Before 1 · After 1 · First lines Before 2, After 2 · [before:2] [after:2]";
        let missing = "Before 0 · After 1 · First lines Before —, After 6 · [after:6]";
        let text = format!("{row}\r\n{missing}\n\"[after:3] [before:5]\"");
        let mut source = Source {
            model: Weak::new(),
            sides: [1, 0],
            links: reviewed(&text),
        };
        let reply =
            "[after:3] [before:5] [before:6] [after:02] [after:2] [after:2] [before:2] [after:6]";
        assert_eq!(
            source.cited(reply),
            [
                Reference { side: 1, line: 2 },
                Reference { side: 0, line: 2 },
                Reference { side: 1, line: 6 },
            ]
        );
        let edited = text
            .replace("[after:2]", "[after:7]")
            .replace("After 2 ·", "After 7 ·");
        source.retain_reviewed(&format!("{edited}\n{missing}"));
        assert_eq!(
            source.cited(&format!("{reply} [after:7]")),
            [Reference { side: 0, line: 2 }]
        );
    }
}
