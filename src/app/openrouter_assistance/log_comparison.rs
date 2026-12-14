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
    included: BTreeSet<Reference>,
}

impl Source {
    pub(super) fn new(model: &Arc<Comparison>, sides: [usize; 2], evidence: &str) -> Self {
        let links = reviewed(evidence);
        Self {
            model: Arc::downgrade(model),
            sides,
            included: links.clone(),
            links,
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
        let (Some(source), Some(last)) = (self.reviewed_logs(), self.turns.last()) else {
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) struct Selection {
    pub(in crate::app) first: [usize; 2],
    pub(in crate::app) last: bool,
    pub(in crate::app) timing: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    tab: TabId,
    sequence: u64,
    turns: usize,
    selection: Selection,
}

impl Target {
    pub(super) fn button(self, ctx: &ViewContext<TerminalApp>) -> KeyedView {
        KeyedView::new(
            "attach-log-change",
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(ctx.callback(move |_| message(Action::AttachLogChange(self))))
                .content("Attach expanded log change"),
        )
    }
}

impl Source {
    // A line belongs to one group in this immutable comparison. Include the
    // pre-edit references so a redacted message cannot silently return.
    fn includes(&self, first: [usize; 2]) -> bool {
        first
            .into_iter()
            .enumerate()
            .any(|(side, line)| self.included.contains(&Reference { side, line }))
    }
}

impl PageState {
    fn reviewed_logs(&self) -> Option<Source> {
        let mut source = self.compared_logs.clone()?;
        for turn in &self.turns {
            if let Some(CapturedOutput::LogChange(change)) = &turn.output
                && Weak::ptr_eq(&change.model, &source.model)
                && change.sides == source.sides
            {
                source.links.extend(&change.links);
                source.included.extend(&change.included);
            }
        }
        Some(source)
    }
}

impl TerminalApp {
    fn expanded_log_change(&self) -> Option<(Target, Source)> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        if page.task != Some(Task::LogComparison)
            || !page.conversation_visible()
            || !page.can_attach()
        {
            return None;
        }
        let source = page.reviewed_logs()?;
        let selection = self.selected_log_change(&source.model, source.sides)?;
        if source.includes(selection.first) {
            return None;
        }
        Some((
            Target {
                tab: self.tabs.active_id()?,
                sequence: page.sequence,
                turns: page.turns.len(),
                selection,
            },
            source,
        ))
    }

    pub(super) fn log_change_target(&self) -> Option<Target> {
        self.expanded_log_change().map(|(target, _)| target)
    }

    pub(super) fn attach_log_change(&mut self, target: Target) {
        if let Some((current, source)) = self.expanded_log_change()
            && current == target
            && let Some(model) = source.model.upgrade()
            && let Some(log_change) = self.expanded_log_evidence(&source.model, source.sides)
            && let Some(page) = self.openrouter_page(target.tab)
        {
            let capture = Source::new(&model, source.sides, &log_change);
            page.stage_excerpt(Attachment::LogChange { log_change });
            page.staged_output = Some(CapturedOutput::LogChange(capture));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completed_changes_block_recapture_even_when_redacted_and_follow_the_current_branch() {
        let row = "Before 0 · After 1 · First lines Before —, After 6 · [after:6]";
        let mut page = PageState::default();
        page.task = Some(Task::LogComparison);
        page.compared_logs = Some(Source {
            model: Weak::new(),
            sides: [1, 0],
            links: BTreeSet::new(),
            included: BTreeSet::new(),
        });
        let finish = |page: &mut PageState| {
            let (ticket, _) = page.begin("test", false);
            page.finish(
                ticket,
                Ok(Outcome::Reply(Reply {
                    text: "[after:6]".into(),
                    model: None,
                    usage: None,
                    truncated: false,
                })),
            );
        };
        finish(&mut page);
        let change = Source {
            model: Weak::new(),
            sides: [1, 0],
            links: reviewed(row),
            included: reviewed(row),
        };
        page.stage_excerpt(Attachment::LogChange {
            log_change: "[redacted]".to_owned(),
        });
        page.staged_output = Some(CapturedOutput::LogChange(change));
        assert!(!page.reviewed_logs().unwrap().includes([0, 6]));
        finish(&mut page);
        let approved = page.reviewed_logs().unwrap();
        assert!(approved.includes([0, 6]));
        assert!(!approved.includes([6, 0]));
        assert!(approved.cited("[after:6]").is_empty());
        page.keep_turns(|index| index == 0);
        assert!(!page.reviewed_logs().unwrap().includes([0, 6]));
    }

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
            included: reviewed(&text),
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
