//! View IDs are local to this process. Saved analyses keep only reviewed text.
use super::*;
use crate::app::log_text::ReviewTarget;
use std::{collections::BTreeSet, ops::RangeInclusive};

mod trim;
pub use trim::Trim;
pub(super) use trim::TrimMenu;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Citation {
    tab: TabId,
    sequence: u64,
    turns: usize,
    view: u64,
    pub(super) number: usize,
}

fn cited_numbers<'a>(
    reply: &str,
    excerpts: impl Iterator<Item = &'a str>,
    retained: RangeInclusive<usize>,
) -> Vec<usize> {
    if !reply.contains("[log:") {
        return Vec::new();
    }
    let mut rows = excerpts
        .flat_map(|text| text.split(['\n', '\r']))
        .filter_map(|row| citations::number(row.split_once(": ")?.0))
        .filter(|number| retained.contains(number))
        .collect::<BTreeSet<_>>();
    reply
        .split("[log:")
        .skip(1)
        .filter_map(|part| citations::number(clip(part, 21).split_once(']')?.0))
        .filter(|number| rows.remove(number))
        .take(8)
        .collect()
}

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
    pub(super) fn log_citations(&self, tab: TabId, app: &TerminalApp) -> Vec<Citation> {
        let Some(view) = self
            .log_source
            .filter(|&v| self.linked_log(v) && self.conversation_visible())
        else {
            return Vec::new();
        };
        let Some(last) = self.turns.last() else {
            return Vec::new();
        };
        let Some(retained) = app.review_log_numbers(view) else {
            return Vec::new();
        };
        // Only completed, reviewed log evidence qualifies. A pending excerpt,
        // question, pasted chat or model answer cannot add a source link.
        let excerpts =
            std::iter::once(self.evidence.as_str()).chain(self.turns.iter().filter_map(|turn| {
                match &turn.attachment {
                    Some(Attachment::LogEntry { log_entry }) => Some(log_entry.as_str()),
                    _ => None,
                }
            }));
        cited_numbers(&last.reply.text, excerpts, retained)
            .into_iter()
            .map(|number| Citation {
                tab,
                sequence: self.sequence,
                turns: self.turns.len(),
                view,
                number,
            })
            .collect()
    }

    fn linked_log(&self, view: u64) -> bool {
        self.task == Some(Task::LogEntry) && self.log_source == Some(view)
    }
}

impl TerminalApp {
    pub(in crate::app) fn log_review_tab(&self, view: u64) -> Option<TabId> {
        self.tabs.entries().iter().find_map(|entry| {
            matches!(&entry.value.page, Page::OpenRouter(page) if page.linked_log(view))
                .then_some(entry.id)
        })
    }

    pub(super) fn inspect_log_citation(
        &mut self,
        citation: Citation,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() == Some(citation.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page.log_citations(citation.tab, self).contains(&citation)
        {
            self.reveal_reviewed_log_line(citation.view, citation.number, ctx);
        }
    }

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
    fn only_unique_reviewed_log_rows_in_this_capture_can_be_inspected() {
        let evidence = [
            "1: dropped\r3: [redacted]\r4: quoted [log:7]",
            "8: more\n9: last",
        ];
        let reply = "[log:1] [log:8] [log:03] [log:3] [log:3] [log:7] [log:10] [log:-4] [log:9] [log: 4] [log:4";
        assert_eq!(cited_numbers(reply, evidence.into_iter(), 2..=9), [8, 3, 9]);
        let evidence = (1..=12).map(|n| format!("{n}: entry")).collect::<Vec<_>>();
        let reply: String = (1..=12).rev().map(|n| format!("[log:{n}]")).collect();
        assert_eq!(
            cited_numbers(&reply, evidence.iter().map(String::as_str), 1..=12),
            [12, 11, 10, 9, 8, 7, 6, 5]
        );
    }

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
