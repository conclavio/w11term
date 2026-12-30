//! View IDs are local to this process. Saved analyses keep only reviewed text.
use super::*;
use crate::app::log_text::ReviewTarget;
use std::{collections::BTreeSet, ops::RangeInclusive};

mod trim;
pub(super) use trim::TrimMenu;
pub use trim::{RelativeTime, Trim};

fn row_number(row: &str) -> Option<usize> {
    citations::number(row.split_once(": ")?.0)
}

// Only compare against log excerpts in the active conversation. In particular,
// never keep a separate copy of a value that the user replaced or removed.
fn protect_overlap<'a>(fresh: &str, previous: impl Iterator<Item = &'a str>) -> String {
    let rows = fresh
        .split('\n')
        .filter_map(|line| Some((row_number(line)?, line)))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut withheld = BTreeSet::new();
    for prior in previous {
        let mut seen = BTreeSet::new();
        for line in prior.split(['\r', '\n']) {
            if let Some(n) = row_number(line)
                && let Some(&original) = rows.get(&n)
            {
                seen.insert(n);
                if line != original {
                    withheld.insert(n);
                }
            }
        }
        // A manual edit may have removed an entire numbered row. Check
        // the declared range against the new rows without expanding it.
        if let Some(range) = declared_range(prior) {
            for &n in rows.keys() {
                if range.contains(&n) && !seen.contains(&n) {
                    withheld.insert(n);
                }
            }
        }
    }
    if withheld.is_empty() {
        return fresh.to_owned();
    }
    fresh
        .split('\n')
        .map(|row| match row_number(row) {
            Some(n) if withheld.contains(&n) => format!("{n}: [withheld here]"),
            _ => row.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn declared_range(excerpt: &str) -> Option<RangeInclusive<usize>> {
    let label = excerpt
        .split(['\r', '\n'])
        .find_map(|line| line.strip_prefix("Page excerpt, "))?;
    let (span, _) = label.split_once('.')?;
    if let Some(n) = span.strip_prefix("line ").and_then(citations::number) {
        return Some(n..=n);
    }
    let (first, last) = span.strip_prefix("lines ")?.split_once('–')?;
    Some(citations::number(first)?..=citations::number(last)?)
}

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
    let rows = excerpts
        .flat_map(|text| text.split(['\n', '\r']))
        .filter(|row| !row.ends_with(": [withheld here]"))
        .filter_map(row_number)
        .filter(|number| retained.contains(number))
        .collect::<BTreeSet<_>>();
    resolve_rows(reply, None, rows)
}

fn resolve_rows(reply: &str, capture: Option<usize>, mut rows: BTreeSet<usize>) -> Vec<usize> {
    reply
        .split("[log:")
        .skip(1)
        .filter_map(|part| {
            let tag = clip(part, 42).split_once(']')?.0;
            let line = match capture {
                Some(expected) => {
                    let (ordinal, line) = tag.split_once(':')?;
                    (citations::number(ordinal)? == expected).then_some(line)?
                }
                None => tag,
            };
            citations::number(line)
        })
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
        if !self.conversation_visible() {
            return Vec::new();
        }
        let Some(last) = self.turns.last() else {
            return Vec::new();
        };
        // Only completed, reviewed log evidence qualifies. A pending excerpt,
        // question, pasted chat or model answer cannot add a source link.
        let (view, numbers) = if let Some((view, link)) = self.reader_link() {
            (view, self.cited_reader_rows(&last.reply.text, &link))
        } else {
            let Some((view, retained)) = app.reviewed_log_range() else {
                return Vec::new();
            };
            let numbers = if self.linked_interval_log(app) || self.linked_comparison_log(app) {
                self.cited_health_rows(&last.reply.text, view, retained)
            } else if self.linked_log(view) {
                cited_numbers(&last.reply.text, self.reviewed_log_excerpts(), retained)
            } else {
                return Vec::new();
            };
            (view, numbers)
        };
        numbers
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

    // Each detached entry has exactly one possible line. Check its own
    // reviewed text, so renumbering a row cannot link to a different entry.
    fn reviewed_reader_lines<'a>(
        &'a self,
        link: &'a reader::Link,
    ) -> impl DoubleEndedIterator<Item = &'a Arc<reader::Line>> {
        let original = link
            .original
            .get()
            .map(|line| (line, self.evidence.as_str()));
        let attached = self.turns.iter().filter_map(|turn| {
            let CapturedOutput::ReaderLine(line) = turn.output.as_ref()? else {
                return None;
            };
            let Attachment::LogEntry { log_entry } = turn.attachment.as_ref()? else {
                return None;
            };
            Some((line, log_entry.as_str()))
        });
        original
            .into_iter()
            .chain(attached)
            .filter_map(|(line, text)| {
                text.split(['\r', '\n'])
                    .any(|row| {
                        row_number(row) == Some(line.0) && !row.ends_with(": [withheld here]")
                    })
                    .then_some(line)
            })
    }

    pub(super) fn reader_position<'a>(
        &'a self,
        link: &'a reader::Link,
        number: Option<usize>,
    ) -> Option<&'a Arc<reader::Line>> {
        match number {
            Some(n) => self.reviewed_reader_lines(link).rfind(|line| line.0 == n),
            None => link.original.get(),
        }
    }

    fn cited_reader_rows(&self, reply: &str, link: &reader::Link) -> Vec<usize> {
        if !reply.contains("[log:") {
            return Vec::new();
        }
        let rows = self
            .reviewed_reader_lines(link)
            .map(|line| line.0)
            .collect();
        resolve_rows(reply, None, rows)
    }

    fn reviewed_log_excerpts(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.evidence.as_str()).chain(self.turns.iter().filter_map(|turn| {
            match &turn.attachment {
                Some(Attachment::LogEntry { log_entry }) => Some(log_entry.as_str()),
                _ => None,
            }
        }))
    }

    fn linked_log(&self, view: u64) -> bool {
        self.task == Some(Task::LogEntry) && self.log_source == Some(view)
    }

    pub(super) fn stage_reader_entry(&mut self, text: &str, number: usize, repeated: bool) {
        let mut log_entry = protect_overlap(text, self.reviewed_log_excerpts());
        // A detached draft can lose both the numbered row and its header
        // during manual editing. Never use the reader to undo that edit.
        if repeated
            && let Some((header, row)) = text.rsplit_once('\n')
            && !self
                .reviewed_log_excerpts()
                .any(|part| part.split(['\r', '\n']).any(|line| line == row))
        {
            log_entry = format!("{header}\n{number}: [withheld here]");
        }
        self.stage_excerpt(Attachment::LogEntry { log_entry });
    }
}

#[derive(Clone)]
pub(super) struct HealthLog {
    view: u64,
    ordinal: usize,
    rows: BTreeSet<usize>,
}

impl HealthLog {
    pub(super) fn retain_reviewed(&mut self, text: &str) {
        // A draft is editable. Neither an invented row nor a renamed capture
        // should be able to add links into the local journal.
        if !text.starts_with(&format!("Health log {} · ", self.ordinal)) {
            self.rows.clear();
            return;
        }
        let reviewed = text
            .split(['\r', '\n'])
            .filter(|line| !line.ends_with(": [withheld here]"))
            .filter_map(row_number)
            .collect::<BTreeSet<_>>();
        self.rows.retain(|n| reviewed.contains(n));
    }
}

impl PageState {
    pub(super) fn linked_comparison_log(&self, app: &TerminalApp) -> bool {
        self.reviewed_comparison.as_ref().is_some_and(|source| {
            self.task == Some(source.task())
                && !self.turns.is_empty()
                && self.inspection_review.as_ref() == Some(source)
                && source.owns_log(app)
        })
    }

    pub(super) fn linked_interval_log(&self, app: &TerminalApp) -> bool {
        self.task == Some(Task::HealthInterval)
            && !self.turns.is_empty()
            && self
                .health_history
                .upgrade()
                .is_some_and(|history| app.owns_interval_log(&history))
    }

    fn health_logs(&self) -> impl Iterator<Item = (&HealthLog, &str)> {
        self.turns.iter().filter_map(|turn| {
            let CapturedOutput::HealthLog(source) = turn.output.as_ref()? else {
                return None;
            };
            let Attachment::HealthLog { health_log } = turn.attachment.as_ref()? else {
                return None;
            };
            Some((source, health_log.as_str()))
        })
    }

    fn cited_health_rows(
        &self,
        reply: &str,
        view: u64,
        retained: RangeInclusive<usize>,
    ) -> Vec<usize> {
        let mut captures = self
            .health_logs()
            .map(|(source, _)| source)
            .filter(|source| source.view == view)
            .peekable();
        let Some(ordinal) = captures.peek().map(|source| source.ordinal) else {
            return Vec::new();
        };
        let rows = captures
            .flat_map(|source| source.rows.iter().copied())
            .filter(|n| retained.contains(n))
            .collect();
        resolve_rows(reply, Some(ordinal), rows)
    }

    fn stage_health_log(&mut self, view: u64, text: &str) {
        // Line 3 of one capture is unrelated to line 3 of another, even
        // if the same service was opened a second time.
        let mut ordinal = 1;
        for (source, _) in self.health_logs() {
            if source.view == view {
                ordinal = source.ordinal;
                break;
            }
            ordinal = ordinal.max(source.ordinal + 1);
        }
        let rows = protect_overlap(
            text,
            self.health_logs()
                .filter_map(|(source, previous)| (source.view == view).then_some(previous)),
        );
        self.stage_excerpt(Attachment::HealthLog {
            health_log: format!("Health log {ordinal} · {rows}"),
        });
        self.staged_output = Some(CapturedOutput::HealthLog(HealthLog {
            view,
            ordinal,
            rows: text.lines().filter_map(row_number).collect(),
        }));
    }
}

impl TerminalApp {
    pub(in crate::app) fn reviewing_comparison_log(&self) -> bool {
        matches!(self.tabs.active().map(|tab| &tab.page),
            Some(Page::OpenRouter(page)) if page.linked_comparison_log(self))
    }

    pub(in crate::app) fn reviewing_interval_log(&self) -> bool {
        matches!(self.tabs.active().map(|tab| &tab.page),
            Some(Page::OpenRouter(page)) if page.linked_interval_log(self))
    }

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
            if page.reader_link().is_some() {
                self.restore_reviewed_entry(
                    citation.tab,
                    citation.sequence,
                    citation.view,
                    Some(citation.number),
                );
            } else {
                self.reveal_reviewed_log_line(citation.view, citation.number, ctx);
            }
        }
    }

    pub(in crate::app) fn reviewing_log(&self, view: u64) -> bool {
        matches!(
            self.tabs.active().map(|tab| &tab.page),
            Some(Page::OpenRouter(page)) if page.linked_log(view)
        )
    }

    fn health_log_destination(&self) -> Option<(Target, bool)> {
        let entry = self.active_health_log_entry()?;
        if !self.can_open_window_dialog()
            || self.picker.is_some()
            || self.switcher.is_some()
            || self.incoming.is_some()
            || self.outgoing.is_some()
        {
            return None;
        }
        // Never guess between two analyses of the same open source, even
        // when one is busy or already holds a draft attachment.
        let mut owners = self.tabs.entries().iter().filter_map(|tab| {
            let Page::OpenRouter(page) = &tab.value.page else {
                return None;
            };
            let comparison = page.linked_comparison_log(self)
                && page.reviewed_comparison.as_ref()?.at_origin(self);
            (comparison || page.linked_interval_log(self)).then_some((tab.id, page, comparison))
        });
        let (tab, page, comparison) = owners.next()?;
        if owners.next().is_some() || !page.conversation_visible() || !page.can_attach() {
            return None;
        }
        Some((
            Target {
                tab,
                sequence: page.sequence,
                turns: page.turns.len(),
                entry,
            },
            comparison,
        ))
    }

    pub(in crate::app) fn health_log_attachment_button(
        &self,
        ctx: &ViewContext<Self>,
    ) -> Option<KeyedView> {
        let (target, comparison) = self.health_log_destination()?;
        let destination = if comparison {
            "comparison review"
        } else {
            "Health analysis"
        };
        let label = format!("Attach log line {} to {destination}", target.entry.number);
        Some(KeyedView::new(
            "attach-to-analysis",
            title_tools::button(&label)
                .on_click(ctx.callback(move |_| message(Action::AttachFromHealthLog(target))))
                .content(
                    FontIcon::new()
                        .glyph("\u{e723}")
                        .tooltip_with(title_tools::below(label)),
                ),
        ))
    }

    pub(super) fn attach_from_health_log(&mut self, target: Target, ctx: &ComponentContext<Self>) {
        if self
            .health_log_destination()
            .is_some_and(|(current, _)| current == target)
            && let Some(text) = self.health_log_excerpt(target.entry)
            && let Some(page) = self.openrouter_page(target.tab)
        {
            page.stage_health_log(target.entry.view, &text);
            self.show_follow_up(target.tab, ctx);
        }
    }

    pub(super) fn log_attachment_target(&self) -> Option<Target> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        if !page.conversation_visible() || !page.can_attach() {
            return None;
        }
        let entry = self.health_log_selection()?;
        (page.linked_log(entry.view)
            || page.linked_interval_log(self)
            || page.linked_comparison_log(self))
        .then_some(Target {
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
            if matches!(
                page.task,
                Some(Task::HealthInterval | Task::ServiceComparison | Task::ContainerComparison)
            ) {
                page.stage_health_log(target.entry.view, &log_entry);
            } else {
                let log_entry = protect_overlap(&log_entry, page.reviewed_log_excerpts());
                page.stage_excerpt(Attachment::LogEntry { log_entry });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(page: &mut PageState) {
        let (ticket, _) = page.begin("waiting", false);
        page.finish(
            ticket,
            Ok(Outcome::Reply(Reply {
                text: "Follow the journal.".into(),
                model: None,
                truncated: false,
                usage: None,
            })),
        );
    }

    #[test]
    fn health_excerpts_keep_redactions_and_number_each_capture_separately() {
        let mut page = PageState::default();
        page.task = Some(Task::HealthInterval);
        answer(&mut page);
        let text = "System journal\nSelected log line 3\nClock\nPage excerpt, lines 2–3.\n\n2: private\n3: stalled";
        page.question = "What changed?".into();
        page.stage_health_log(101, text);
        let draft = page.attachment.as_mut().unwrap().text_mut();
        assert!(draft.starts_with("Health log 1 · System journal"));
        *draft = draft.replace("private", "[redacted]");
        assert_eq!(page.question, "What changed?");
        answer(&mut page);
        page.stage_health_log(102, text);
        let draft = page.attachment.as_deref().unwrap();
        assert!(draft.starts_with("Health log 2 · System journal"));
        assert!(draft.contains("2: private"));
        answer(&mut page);
        page.stage_health_log(101, text);
        let draft = page.attachment.as_deref().unwrap();
        assert!(draft.starts_with("Health log 1 · System journal"));
        assert!(draft.contains("2: [withheld here]") && !draft.contains("private"));
        assert!(draft.contains("3: stalled"));
        assert_eq!(page.health_logs().count(), 2);
    }

    #[test]
    fn health_log_references_require_the_original_capture_and_a_reviewed_row() {
        let mut page = PageState::default();
        page.task = Some(Task::HealthInterval);
        answer(&mut page);
        let text = "System journal\nSelected log line 3\nClock\nPage excerpt, lines 1–4.\n\n1: trimmed\n2: sensitive\n3: event\n4: withheld";
        let tags = "[log:1:5] [log:1:4] [log:1:1] [log:1:3] [log:2:2] [log:1:2] [log:1:3]";
        page.stage_health_log(42, text);
        assert!(page.cited_health_rows(tags, 42, 1..=10).is_empty());
        let draft = page.attachment.as_mut().unwrap().text_mut();
        *draft = draft
            .replace("1: trimmed", "")
            .replace("sensitive", "[redacted]")
            .replace("4: withheld", "4: [withheld here]\r5: inserted");
        answer(&mut page);
        assert_eq!(page.cited_health_rows(tags, 42, 1..=10), [3, 2]);
        assert_eq!(page.cited_health_rows(tags, 42, 3..=10), [3]);
        assert!(page.cited_health_rows(tags, 43, 1..=10).is_empty());
        assert!(
            page.cited_health_rows(
                "[log:3] [log:01:3] [log:1:03] [log:1:+3] [log:1:3:2] [log:1:3",
                42,
                1..=10
            )
            .is_empty()
        );
        page.stage_health_log(43, text);
        answer(&mut page);
        assert_eq!(page.cited_health_rows(tags, 43, 1..=10), [2]);
        page.stage_health_log(43, text);
        let draft = page.attachment.as_mut().unwrap().text_mut();
        *draft = draft.replace("Health log 2", "Health log 1");
        answer(&mut page);
        assert_eq!(page.cited_health_rows(tags, 43, 1..=10), [2]);
        assert!(page.health_logs().last().unwrap().0.rows.is_empty());
    }

    #[test]
    fn overlap_keeps_new_and_unchanged_rows_but_never_restores_edited_ones() {
        let original = "Source\nSelected log line 9\nClock\nPage excerpt, lines 7–11.\n\n7: abc\n8: secret\n9: secret\n10: secret\n11: ok";
        let prior = [
            "Page excerpt, lines 6–9.\r\r7: abc\r8: [redacted]\r9: custom alias",
            "Page excerpt, lines 10–11.\r\n\r\n11: ok",
        ];
        let safe = protect_overlap(original, prior.into_iter());
        assert_eq!(safe, original.replace("secret", "[withheld here]"));
        assert_eq!(
            cited_numbers(
                "[log:8] [log:10] [log:11]",
                prior.into_iter().chain([safe.as_str()]),
                1..=11
            ),
            [8, 11]
        );
        assert_eq!(protect_overlap(original, [safe.as_str()].into_iter()), safe);
        assert_eq!(protect_overlap(original, std::iter::empty()), original);
    }

    #[test]
    fn selected_line_is_protected_even_on_its_own_or_after_a_timestamp_change() {
        let row = "82: secret";
        for text in [
            "Page excerpt, line 82.\n\n",
            "82: 15:03 [redacted]",
            "82: \n82: secret",
        ] {
            assert_eq!(
                protect_overlap(row, [text].into_iter()),
                "82: [withheld here]"
            );
        }
        assert_eq!(protect_overlap(row, ["182: secret"].into_iter()), row);
        assert_eq!(
            protect_overlap(
                row,
                ["Page excerpt, lines 3–18446744073709551615."].into_iter()
            ),
            "82: [withheld here]"
        );
    }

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
    fn detached_citations_use_the_latest_reviewed_position_but_back_keeps_the_original() {
        let link = reader::Link::register(None, |_, _| {}, || {});
        let original = link.original.get_or_init(|| Arc::new(reader::Line(7)));
        let later = Arc::new(reader::Line(7));
        let mut page = PageState::default();
        page.task = Some(Task::LogEntry);
        page.evidence = "7: original".into();
        answer(&mut page);
        page.stage_reader_entry("7: original", 7, true);
        page.staged_output = Some(CapturedOutput::ReaderLine(later.clone()));
        assert!(Arc::ptr_eq(
            page.reader_position(&link, Some(7)).unwrap(),
            original
        ));
        answer(&mut page);
        assert!(Arc::ptr_eq(
            page.reader_position(&link, Some(7)).unwrap(),
            &later
        ));
        assert!(Arc::ptr_eq(
            page.reader_position(&link, None).unwrap(),
            original
        ));
        page.turns.pop();
        assert!(Arc::ptr_eq(
            page.reader_position(&link, Some(7)).unwrap(),
            original
        ));
    }

    #[test]
    fn detached_citations_are_bound_to_their_own_completed_and_retained_entries() {
        let link = reader::Link::register(None, |_, _| {}, || {});
        link.original.get_or_init(|| Arc::new(reader::Line(7)));
        let mut page = PageState::default();
        page.task = Some(Task::LogEntry);
        page.evidence = "7: [redacted]\n8: invented\n9: invented".into();
        let tags = "[log:8] [log:9] [log:10] [log:11] [log:7] [log:7]";
        answer(&mut page);
        for (n, edited) in [
            (8, "9: renamed"),
            (9, "9: [withheld here]"),
            (10, "10: original"),
        ] {
            page.stage_reader_entry(edited, n, false);
            page.staged_output = Some(CapturedOutput::ReaderLine(Arc::new(reader::Line(n))));
            assert_eq!(page.cited_reader_rows(tags, &link), [7]);
            answer(&mut page);
        }
        assert_eq!(page.cited_reader_rows(tags, &link), [10, 7]);
        page.turns.pop();
        assert_eq!(page.cited_reader_rows(tags, &link), [7]);
        page.evidence.clear();
        assert!(page.cited_reader_rows(tags, &link).is_empty());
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
