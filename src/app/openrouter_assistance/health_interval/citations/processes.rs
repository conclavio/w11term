//! Process aliases have meaning only inside the frozen Health history.
//! Keep the rows used for review, never the local mapping to process identities.
use super::*;
use crate::app::openrouter_assistance::citations::number;

#[derive(Clone, Default)]
pub(super) struct Rows(BTreeMap<usize, Vec<String>>);

impl Rows {
    pub(super) fn from_text(selection: health::IntervalReview, text: &str) -> Self {
        let mut rows = Self::default();
        if selection.includes_processes() {
            for line in text.split(['\r', '\n']) {
                if let Some((alias, _)) = line.strip_prefix('P').and_then(|s| s.split_once(" · "))
                    && let Some(id) = number(alias)
                {
                    rows.0.entry(id).or_default().push(line.to_owned());
                }
            }
        }
        rows
    }

    // An alias can occur in both CPU and RSS. Redacting either row prevents
    // that excerpt from opening the combined local card.
    pub(super) fn retain_reviewed(&mut self, approved: &Self) {
        self.0.retain(|id, lines| approved.0.get(id) == Some(lines));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ProcessCitation {
    tab: TabId,
    sequence: u64,
    turns: usize,
    pub(in crate::app::openrouter_assistance) number: usize,
    selection: health::IntervalReview,
}

impl ProcessCitation {
    pub(in crate::app::openrouter_assistance) fn view(
        self,
        page: &PageState,
        app: &TerminalApp,
    ) -> View {
        page.health_history
            .upgrade()
            .and_then(|visit| app.cited_process_view(&visit, self.selection, self.number))
            .unwrap_or_else(View::empty)
    }
}

impl PageState {
    fn cited_processes(&self) -> Vec<(usize, health::IntervalReview)> {
        let Some(last) = self.turns.last() else {
            return Vec::new();
        };
        if !last.reply.text.contains("[process:P") {
            return Vec::new();
        }
        // Resolve each alias against its most recent completed review. Staged
        // follow-ups and aliases without both reviewed endpoints cannot win.
        let mut reviewed = BTreeMap::new();
        for source in self.interval_sources() {
            let (selected, baseline) = source.selection.offsets();
            if source.offsets.contains(&selected)
                && baseline.is_none_or(|age| source.offsets.contains(&age))
            {
                for &id in source.processes.0.keys() {
                    reviewed.insert(id, source.selection);
                }
            }
        }
        last.reply
            .text
            .split("[process:P")
            .skip(1)
            .filter_map(|part| number(clip(part, 21).split_once(']')?.0))
            .filter_map(|id| Some((id, reviewed.remove(&id)?)))
            .take(8)
            .collect()
    }

    pub(in crate::app::openrouter_assistance) fn process_citations(
        &self,
        tab: TabId,
        app: &TerminalApp,
    ) -> Vec<ProcessCitation> {
        if self.task != Some(Task::HealthInterval) || !self.conversation_visible() {
            return Vec::new();
        }
        let Some(visit) = self.health_history.upgrade() else {
            return Vec::new();
        };
        self.cited_processes()
            .into_iter()
            .filter_map(|(number, selection)| {
                app.health_citation(&visit, selection.offsets().0)?;
                Some(ProcessCitation {
                    tab,
                    sequence: self.sequence,
                    turns: self.turns.len(),
                    number,
                    selection,
                })
            })
            .collect()
    }
}

impl TerminalApp {
    pub(in crate::app::openrouter_assistance) fn inspect_process_citation(
        &mut self,
        target: ProcessCitation,
    ) {
        if self.tabs.active_id() == Some(target.tab)
            && let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
            && page.process_citations(target.tab, self).contains(&target)
            && let Some(page) = self.openrouter_page(target.tab)
        {
            page.process_focus = (page.process_focus != Some(target)).then_some(target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete(page: &mut PageState) {
        let (ticket, _) = page.begin("review", false);
        page.finish(ticket, Ok(Outcome::Reply(Reply {
            text: "[process:P1] [process:P2] [process:P01] [process:P3] [process:P1] [process:4] [process:P+4] [process:P4".into(),
            model:None, truncated:false,usage:None,
        })));
    }

    #[test]
    fn only_unedited_process_rows_survive_review_and_an_invented_alias_never_links() {
        let selection = health::IntervalReview::for_core(1).with_processes();
        let header = format!("Selected · {}", health::review_offset(0));
        let text = format!("{header}\nP1 · 55.0%\nP2 · 40.0%\nP4 · 10.0%\nP2 · 13.0 MiB");
        for (with_processes, heading, want_link) in [
            (true, true, true),
            (true, false, false),
            (false, true, false),
        ] {
            let mut page = PageState::default();
            page.task = Some(Task::HealthInterval);
            let view = if with_processes {
                selection
            } else {
                health::IntervalReview::for_core(1)
            };
            page.interval_source = Some(Source::new(view, &text));
            page.evidence = format!(
                "{}\r\nP1 · 55.0%\rP2 · 40.0%\nP4 · 10.0%\nP2 · [redacted]\nP3 · 63.0%",
                if heading { header.as_str() } else { "removed" }
            );
            complete(&mut page);
            if want_link {
                assert!(page.cited_processes() == [(1, selection)]);
            } else {
                assert!(page.cited_processes().is_empty());
            }
        }
    }

    #[test]
    fn only_completed_attachments_update_the_local_readings_for_a_process() {
        let mut page = PageState::default();
        page.task = Some(Task::HealthInterval);
        let first = health::IntervalReview::for_core(1).with_processes();
        let next = health::IntervalReview::for_core(4).with_processes();
        let text = format!("Selected · {}\nP1 · 10.0%", health::review_offset(0));
        page.interval_source = Some(Source::new(first, &text));
        page.evidence = text.clone();
        complete(&mut page);
        page.stage_excerpt(Attachment::HealthInterval {
            health_interval: text.clone(),
        });
        page.staged_output = Some(CapturedOutput::Interval(Source::new(next, &text)));
        assert!(page.cited_processes() == [(1, first)]);
        complete(&mut page);
        assert!(page.cited_processes() == [(1, next)]);
        page.keep_turns(|i| i == 0);
        assert!(page.cited_processes() == [(1, first)]);
    }
}
