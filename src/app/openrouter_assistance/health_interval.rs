//! A Health conversation follows one open history. The link never goes into
//! a saved transcript. Each attachment contains only the reviewed readings.
use super::*;

mod citations;
pub(super) use citations::Source;
pub use citations::{Citation, ProcessCitation};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    tab: TabId,
    sequence: u64,
    turns: usize,
    selection: health::IntervalReview,
}

impl Target {
    pub(super) fn restore_button(self, ctx: &ViewContext<TerminalApp>) -> View {
        let label = self.selection.restore_label();
        title_tools::button(label)
            .grid_column(2)
            .on_click(ctx.callback(move |_| message(Action::RestoreInterval(self))))
            .content(FontIcon::new().glyph("\u{e81c}").tooltip_with(title_tools::below(format!(
                "{label} · Show the last shared Health charts, baseline and filters. Local readings may include details removed before sending."
            ))))
    }

    pub(super) fn button(self, ctx: &ViewContext<TerminalApp>) -> KeyedView {
        let label = self.selection.attachment_label();
        KeyedView::new(
            "attach-interval",
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .automation_name(&label)
                .on_click(ctx.callback(move |_| message(Action::AttachInterval(self))))
                .content(label),
        )
    }
}

impl TerminalApp {
    pub(super) fn restore_reviewed_interval(&mut self, target: Target) {
        if self.tabs.active_id() == Some(target.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page.reviewed_interval(target.tab, self) == Some(target)
            && let Some(visit) = page.health_history.upgrade()
        {
            self.show_health_review(&visit, target.selection, None);
        }
    }

    pub(in crate::app) fn interval_analysis_tab(&self, history: &Arc<()>) -> Option<TabId> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        (page.task == Some(Task::HealthInterval)
            && !page.turns.is_empty()
            && page.conversation_visible()
            && page.health_history.ptr_eq(&Arc::downgrade(history)))
        .then_some(self.tabs.active_id()?)
    }

    fn interval_attachment(&self) -> Option<(Target, Arc<()>)> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        if page.task != Some(Task::HealthInterval)
            || !page.conversation_visible()
            || !page.can_attach()
        {
            return None;
        }
        let visit = page.health_history.upgrade()?;
        let selection = self.selected_health_interval(&visit)?;
        Some((
            Target {
                tab: self.tabs.active_id()?,
                sequence: page.sequence,
                turns: page.turns.len(),
                selection,
            },
            visit,
        ))
    }

    pub(super) fn interval_attachment_target(&self) -> Option<Target> {
        self.interval_attachment().map(|(target, _)| target)
    }

    pub(super) fn attach_health_interval(&mut self, target: Target) {
        if let Some((current, visit)) = self.interval_attachment()
            && current == target
            && let Some(health_interval) = self.health_interval_evidence(&visit, target.selection)
            && let Some(page) = self.openrouter_page(target.tab)
        {
            let source = Source::new(target.selection, &health_interval);
            page.stage_excerpt(Attachment::HealthInterval { health_interval });
            page.staged_output = Some(CapturedOutput::Interval(source));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_recent_analyses_retain_the_link_and_they_do_not_keep_the_history_alive() {
        let visit = Arc::new(());
        let mut page = PageState::default();
        page.task = Some(Task::HealthInterval);
        page.health_history = Arc::downgrade(&visit);
        page.question = "Compare these intervals".into();
        page.stage_excerpt(Attachment::HealthInterval {
            health_interval: "CPU 1 · 49%".into(),
        });
        page.switch_away();
        assert!(page.health_history.upgrade().is_none());
        page.resume(page.sequence);
        assert!(Arc::ptr_eq(&page.health_history.upgrade().unwrap(), &visit));
        assert_eq!(page.attachment.as_deref(), Some("CPU 1 · 49%"));
        assert_eq!(page.question, "Compare these intervals");
        drop(visit);
        assert!(page.health_history.upgrade().is_none());
        assert_eq!(page.attachment.as_deref(), Some("CPU 1 · 49%"));
    }
}
