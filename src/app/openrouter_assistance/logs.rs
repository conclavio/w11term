//! View IDs are local to this process. Saved analyses keep only reviewed text.
use super::*;
use crate::app::log_text::ReviewTarget;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    tab: TabId,
    sequence: u64,
    turns: usize,
    entry: ReviewTarget,
}

impl Target {
    pub(super) fn button(self, ctx: &ViewContext<TerminalApp>) -> KeyedView {
        let label = format!("Attach log line {} to follow-up", self.entry.number);
        KeyedView::new(
            "attach-log",
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(ctx.callback(move |_| message(Action::AttachLog(self))))
                .content(label),
        )
    }
}

impl PageState {
    fn linked_log(&self, view: u64) -> bool {
        self.task == Some(Task::LogEntry) && self.log_source == Some(view)
    }
}

impl TerminalApp {
    pub(in crate::app) fn reviewing_log(&self, view: u64) -> bool {
        matches!(
            self.tabs.active().map(|tab| &tab.page),
            Some(Page::OpenRouter(page)) if page.linked_log(view)
        )
    }

    pub(super) fn log_attachment_target(&self) -> Option<Target> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        if !page.conversation_visible() || !page.can_attach() {
            return None;
        }
        let entry = self.health_log_selection()?;
        page.linked_log(entry.view).then_some(Target {
            tab: self.tabs.active_id()?,
            sequence: page.sequence,
            turns: page.turns.len(),
            entry,
        })
    }

    pub(super) fn attach_log_entry(&mut self, target: Target) {
        if self.log_attachment_target() == Some(target)
            && let Some(log_entry) = self.health_log_excerpt(target.entry)
            && let Some(page) = self.openrouter_page(target.tab)
        {
            page.stage_excerpt(Attachment::LogEntry { log_entry });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_volatile_history_can_relink_a_log_review() {
        let mut page = PageState::default();
        page.task = Some(Task::LogEntry);
        page.log_source = Some(42);
        page.question = "What failed?".into();
        assert!(page.linked_log(42));
        page.switch_away();
        assert!(!page.linked_log(42));
        page.resume(page.sequence);
        assert!(page.linked_log(42));
        assert!(!page.linked_log(43));
        let attachment = Attachment::LogEntry {
            log_entry: "Selected log line 9\r9: sample".into(),
        };
        let json = serde_json::to_string(&attachment).unwrap();
        let restored: Attachment = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.label(), "Attached log excerpt");
        assert!(!json.contains("42"));
        assert_eq!(&*restored.normalized(), "Selected log line 9\n9: sample");
    }
}
