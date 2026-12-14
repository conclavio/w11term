//! Follow-ups can move between the three rankings of a profile pair.
//! Give each extra its own number independent of the currently visible sort.
use super::*;
use sha2::{Digest, Sha256};

pub(super) fn fingerprint(text: &str) -> [u8; 32] {
    Sha256::digest(text.replace("\r\n", "\n").replace('\r', "\n")).into()
}

#[derive(Clone)]
pub(in crate::app) struct Selection {
    pub(in crate::app) ranking: Ranking,
    pub(in crate::app) index: usize,
}

impl Selection {
    fn same(&self, other: &Self) -> bool {
        self.index == other.index && self.ranking.same(&other.ranking)
    }
}

impl Ranking {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Stack(a), Self::Stack(b)) => a.ptr_eq(b),
            (Self::Symbol(a), Self::Symbol(b)) => a.ptr_eq(b),
            (Self::Caller(a), Self::Caller(b)) => a.ptr_eq(b),
            _ => false,
        }
    }
}

#[derive(Clone)]
pub(in crate::app::openrouter_assistance) struct Extra {
    pub(super) selection: Selection,
    pub(super) number: usize,
    original: [u8; 32],
    metric: String,
    pub(super) approved: bool,
}

impl Extra {
    fn capture(selection: Selection, number: usize, text: &mut String) -> Option<Self> {
        let line = text.strip_suffix('\n')?.rsplit('\n').next()?;
        let suffix = format!(" · [cpu-extra:{number}]");
        let metric = format!("{line}{suffix}");
        text.pop();
        let _ = writeln!(text, "{suffix}");
        Some(Self {
            selection,
            number,
            original: fingerprint(text),
            metric,
            approved: false,
        })
    }
}

impl Source {
    pub(in crate::app) fn bind(&mut self, comparison: &Arc<Comparison>, text: &str) {
        self.model = Arc::downgrade(comparison);
        self.original = fingerprint(text);
    }

    pub(in crate::app::openrouter_assistance) fn approve(&mut self, extra: &mut Extra, text: &str) {
        self.withhold_names |= extra.original != fingerprint(text);
        self.last_extra = extra.number;
        let suffix = format!(" · [cpu-extra:{}]", extra.number);
        let mut lines = text
            .split(['\r', '\n'])
            .filter(|line| line.ends_with(&suffix));
        extra.approved = lines.next() == Some(extra.metric.as_str()) && lines.next().is_none();
    }
}

#[derive(Clone)]
pub struct Target {
    tab: TabId,
    sequence: u64,
    turns: usize,
    number: usize,
    selection: Selection,
    withhold_names: bool,
}

impl Target {
    pub(in crate::app::openrouter_assistance) fn button(
        self,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let kind = match self.selection.ranking {
            Ranking::Stack(_) => "stack",
            Ranking::Symbol(_) => "symbol",
            Ranking::Caller(_) => "caller path",
        };
        let label = format!("Attach selected CPU {kind}");
        KeyedView::new(
            "attach-cpu-change",
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(ctx.callback(move |_| message(Action::AttachCpuChange(self.clone()))))
                .content(label),
        )
    }
}

impl PageState {
    pub(super) fn cpu_extras(&self) -> impl Iterator<Item = &Extra> {
        self.turns.iter().filter_map(|turn| match &turn.output {
            Some(CapturedOutput::CpuChange(extra)) => Some(extra),
            _ => None,
        })
    }
}

impl TerminalApp {
    pub(in crate::app::openrouter_assistance) fn cpu_change_target(&self) -> Option<Target> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        if page.task != Some(Task::CpuComparison)
            || !page.can_attach()
            || !page.conversation_visible()
        {
            return None;
        }
        let source = page.cpu_comparison.as_ref()?;
        let selection = self.flame_graph.selected_review_change(&source.model)?;
        if (source.ranking.same(&selection.ranking)
            && source.included.contains(&(selection.index + 1)))
            || page
                .cpu_extras()
                .any(|extra| extra.selection.same(&selection))
        {
            return None;
        }
        Some(Target {
            tab: self.tabs.active_id()?,
            sequence: page.sequence,
            turns: page.turns.len(),
            number: source.last_extra.checked_add(1)?,
            selection,
            withhold_names: source.withhold_names,
        })
    }

    pub(in crate::app::openrouter_assistance) fn attach_cpu_change(&mut self, target: &Target) {
        if let Some(now) = self.cpu_change_target()
            && (now.tab, now.sequence, now.turns, now.number)
                == (target.tab, target.sequence, target.turns, target.number)
            && now.selection.same(&target.selection)
            && let Some(mut cpu_change) = now.selection.evidence(now.withhold_names)
            && let Some(extra) = Extra::capture(now.selection, now.number, &mut cpu_change)
            && let Some(page) = self.openrouter_page(now.tab)
        {
            page.stage_excerpt(Attachment::CpuChange { cpu_change });
            page.staged_output = Some(CapturedOutput::CpuChange(extra));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_endings_are_harmless_but_an_edit_hides_names_on_later_turns() {
        let ranking = Ranking::Stack(Weak::new());
        let mut source = Source::new(ranking.clone());
        source.original = fingerprint("example\nBefore 12");
        source.retain_reviewed("example\rBefore 12");
        assert!(!source.withhold_names);
        let selection = Selection { ranking, index: 4 };
        let mut text = "new stack\nBefore 7 · After 8\n".to_owned();
        let mut first = Extra::capture(selection.clone(), 1, &mut text).unwrap();
        assert!(!first.approved);
        source.approve(&mut first, &text.replace('\n', "\r\n"));
        assert!(first.approved && !source.withhold_names);
        let mut second =
            Extra::capture(selection, 2, &mut "second\nBefore 2 · After 3\n".to_owned()).unwrap();
        source.approve(&mut second, "[hidden]\nBefore 2 · After 3 · [cpu-extra:2]");
        assert!(second.approved && source.withhold_names);
        assert_eq!(source.last_extra, 2);
        source.approve(
            &mut second,
            "Before 2 · After 3 · [cpu-extra:2]\nBefore 2 · After 3 · [cpu-extra:2]",
        );
        assert!(!second.approved && source.withhold_names);
    }
}
