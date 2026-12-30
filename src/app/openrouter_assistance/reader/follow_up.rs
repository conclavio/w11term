//! Publish a follow-up only to the reader that supplied the active review.
//! The sender offers a specific conversation position, never an arbitrary tab.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) struct Target {
    tab: TabId,
    view: u64,
    sequence: u64,
    turns: usize,
}

#[derive(Default)]
pub(in crate::app::openrouter_assistance) struct Slot(Option<Target>);

impl Slot {
    pub(in crate::app::openrouter_assistance) fn clear(&mut self) {
        if let Some(old) = self.0.take()
            && let Some(link) = Link::get(old.view)
            && link.target.get() == Some(old)
        {
            link.target.set(None);
            (link.changed)();
        }
    }

    fn publish(&mut self, current: Option<Target>) {
        if self.0 == current {
            return;
        }
        self.clear();
        if let Some(target) = current
            && let Some(link) = Link::get(target.view)
        {
            self.0 = Some(target);
            link.target.set(current);
            (link.changed)();
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.clear();
    }
}

impl Link {
    pub(in crate::app) fn follow_up(&self) -> Option<Target> {
        self.target.get()
    }
}

impl PageState {
    fn reader_target(&self, tab: TabId) -> Option<Target> {
        if !self.can_attach() || self.prepare_result {
            return None;
        }
        Some(Target {
            tab,
            view: self.reader_view()?,
            sequence: self.sequence,
            turns: self.turns.len(),
        })
    }
}

impl TerminalApp {
    pub(in crate::app) fn sync_reader_follow_up(&mut self) {
        let Some(id) = self
            .tabs
            .entries()
            .iter()
            .find_map(|tab| matches!(tab.value.page, Page::OpenRouter(_)).then_some(tab.id))
        else {
            return;
        };
        if let Some(page) = self.openrouter_page(id) {
            let current = page.reader_target(id);
            page.reader_slot.publish(current);
        }
    }

    pub(super) fn attach_reader_entry(
        &mut self,
        target: Target,
        link: &Link,
        line: Arc<Line>,
        text: String,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if target.view != link.view || link.target.get() != Some(target) {
            return false;
        }
        let Some(page) = self
            .openrouter_page(target.tab)
            .filter(|page| page.reader_target(target.tab) == Some(target))
        else {
            return false;
        };
        page.stage_reader_entry(&text, line.0, link.shared.borrow().contains(&line.0));
        page.staged_output = Some(CapturedOutput::ReaderLine(line));
        self.show_follow_up(target.tab, ctx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_follow_up_retires_the_old_offer_and_never_fills_another_reader() {
        let first = Link::register(None, |_, _| {}, || {});
        let second = Link::register(None, |_, _| {}, || {});
        let mut slot = Slot::default();
        let t = Target {
            tab: 1,
            view: first.view,
            sequence: 2,
            turns: 1,
        };
        slot.publish(Some(t));
        assert!(first.follow_up() == Some(t));
        assert!(second.follow_up().is_none());
        let new = Target {
            view: second.view,
            ..t
        };
        slot.publish(Some(new));
        assert!(first.follow_up().is_none());
        assert!(second.follow_up() == Some(new));
        drop(slot);
        assert!(second.follow_up().is_none());
    }

    #[test]
    fn detached_follow_up_never_reconstructs_removed_headers_or_edited_rows() {
        let text = excerpt(
            17,
            TimestampFormat::Server,
            false,
            "original private content",
        )
        .unwrap();
        for prior in [
            "completely rewritten",
            "17: [redacted]",
            "Page excerpt, line 17.",
        ] {
            let mut page = PageState::default();
            page.evidence = prior.into();
            page.stage_reader_entry(&text, 17, true);
            let evidence = page.attachment.as_ref().unwrap();
            assert!(evidence.contains("17: [withheld here]"));
            assert!(!evidence.contains("private"));
            assert_eq!(page.evidence, prior);
        }
    }
}
