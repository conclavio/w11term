//! Search a frozen, edited Open Terminal snapshot. No credentials or process
//! metadata are indexed, and staging rechecks the visible search revision.
use super::*;
use crate::input::AnalysisKey;
use line_search::{Excerpt, Quote, Search};
use openrouter::InputLimit;
use std::collections::BTreeSet;

const SEPARATOR: &str = "\n\n";

#[derive(Default)]
pub(super) struct Finder {
    search: Search,
    input: ElementRef<TextBox>,
    // Fixed while Find is open. The earlier runs stay in their own collection.
    reserved: usize,
    // Only kept text can enter the combined draft. Undo removes the last
    // append and releases exactly its source rows for a new search.
    kept: String,
    parts: Vec<(usize, Vec<usize>)>,
    covered: BTreeSet<usize>,
}

impl Finder {
    fn evidence(&self, preview: &Preview, command: &str, limit: InputLimit) -> Option<Quote> {
        let mut header = if self.kept.is_empty() {
            preview.header(command, None)
        } else {
            String::new()
        };
        header.push_str(match self.search.mode {
            Excerpt::Matches => "[Matching lines from edited output]\n",
            _ => "[Excerpt from edited output]\n",
        });
        let room = limit
            .bytes()
            .checked_sub(self.reserved + self.kept.len() + header.len())?;
        let mut quote = if self.kept.is_empty() {
            self.search.for_output(&preview.text, room)?
        } else {
            let room = room.checked_sub(SEPARATOR.len())?;
            let quote = self.search.quote(&preview.text, &self.covered, room)?;
            if quote.rows.is_empty() {
                return Some(quote);
            }
            if quote.text.len() > room {
                return None;
            }
            quote
        };
        header.push_str(&quote.text);
        quote.text = header;
        Some(quote)
    }

    pub(super) fn snapshot(
        &self,
        preview: &Preview,
        command: &str,
        limit: InputLimit,
    ) -> Option<(text_export::Subject, String)> {
        // Once there is a kept preview, it is the only save target. Never
        // append or substitute a match the user is still considering.
        if !self.kept.is_empty() {
            return Some((
                text_export::Subject::OpenTerminalExcerpts,
                self.kept.clone(),
            ));
        }
        let quote = self.evidence(preview, command, limit)?;
        (!quote.rows.is_empty()).then_some((text_export::Subject::OpenTerminalExcerpt, quote.text))
    }

    fn keep(&mut self, preview: &Preview, command: &str, limit: InputLimit) -> bool {
        let Some(quote) = self
            .evidence(preview, command, limit)
            .filter(|q| !q.rows.is_empty())
        else {
            return false;
        };
        self.covered.extend(quote.rows.iter().copied());
        self.parts.push((self.kept.len(), quote.rows));
        if !self.kept.is_empty() {
            self.kept.push_str(SEPARATOR);
        }
        self.kept.push_str(&quote.text);
        true
    }

    fn undo(&mut self) -> bool {
        let Some((offset, rows)) = self.parts.pop() else {
            return false;
        };
        self.kept.truncate(offset);
        for row in rows {
            self.covered.remove(&row);
        }
        true
    }

    fn status(&self, quote: Option<&Quote>) -> String {
        if let Some(error) = self.search.error() {
            return error.into();
        }
        if quote.is_some_and(|q| q.rows.is_empty()) {
            return "Already kept. Move to another match or change your search.".into();
        }
        match self.search.position() {
            None if self.search.query().is_empty() => {
                "Search your edited output. The search phrase stays local.".into()
            }
            None => "No matching text in this output.".into(),
            Some((_, n)) if self.search.mode == Excerpt::Matches => match quote {
                Some(q) if q.limited => format!(
                    "{n} matches · {} lines shown · {}",
                    q.rows.len(),
                    self.search.omission()
                ),
                Some(q) => format!("{n} matches · {} lines shown", q.rows.len()),
                None => format!("{n} matches"),
            },
            Some((at, count)) => format!("Match {at} of {count}"),
        }
    }
}

impl Panel {
    pub(in crate::app::openrouter_assistance) fn can_search(&self) -> bool {
        self.second_file.is_none()
            && self.preview.is_some()
            && self.latest.is_none()
            && !self.fitted
            && self.follow.is_none()
    }

    pub(in crate::app::openrouter_assistance) fn search_number(&self) -> Option<u64> {
        self.finder.as_ref().map(|_| self.search_number)
    }

    pub(super) fn open_search(&mut self) {
        if !self.can_search() || self.finder.is_some() {
            return;
        }
        self.search_number += 1;
        self.ticket = Arc::new(());
        self.staging = Arc::new(());
        self.finder = Some(Finder {
            reserved: self.collection.reserved(),
            ..Default::default()
        });
    }

    pub(in crate::app::openrouter_assistance) fn search_key(&mut self, key: AnalysisKey) {
        match (key, &self.finder) {
            (AnalysisKey::Find, Some(finder)) => {
                let _ = finder.input.request_focus();
            }
            (AnalysisKey::Find, None) => self.open_search(),
            (AnalysisKey::Close, Some(_)) => self.close_search(),
            (AnalysisKey::Next | AnalysisKey::Previous, Some(_)) => {
                self.step(key == AnalysisKey::Previous);
            }
            _ => {}
        }
    }

    fn close_search(&mut self) {
        self.finder = None;
        self.ticket = Arc::new(());
        self.staging = Arc::new(());
    }

    fn step(&mut self, previous: bool) {
        if let (Some(finder), Some(preview)) = (&mut self.finder, &self.preview)
            && finder.search.mode != Excerpt::Matches
            && finder.search.position().is_some_and(|(_, count)| count > 1)
        {
            finder.search.next(&preview.text, previous);
            self.staging = Arc::new(());
        }
    }

    pub(super) fn search_edit(&mut self, edit: Edit, limit: InputLimit) -> Option<String> {
        let finder = self.finder.as_mut()?;
        let preview = self.preview.as_ref()?;
        // A pending match cannot replace or silently join the kept excerpts.
        let edit = match edit {
            Edit::KeepRun(version) if finder.kept.is_empty() => Edit::Use(version),
            Edit::KeepRun(version) => Edit::UseKept(version),
            edit => edit,
        };
        match edit {
            Edit::Back => self.close_search(),
            Edit::Query(text) if finder.search.query() != text => {
                finder.search.update(&preview.text, text);
                self.staging = Arc::new(());
            }
            Edit::Step(version, previous) if Arc::ptr_eq(&self.staging, &version) => {
                self.step(previous)
            }
            Edit::Mode(version, index) if Arc::ptr_eq(&self.staging, &version) => {
                let mode = *Excerpt::ALL.get(index)?;
                if mode != finder.search.mode {
                    finder.search.mode = mode;
                    self.staging = Arc::new(());
                }
            }
            Edit::LastLines(version, last)
                if Arc::ptr_eq(&self.staging, &version) && finder.search.set_last_lines(last) =>
            {
                self.staging = Arc::new(());
            }
            Edit::KeepExcerpt(version) if Arc::ptr_eq(&self.staging, &version) => {
                let command = preview.command(&self.rows)?;
                if finder.keep(preview, command, limit) {
                    self.staging = Arc::new(());
                }
            }
            Edit::UndoExcerpt(version) if Arc::ptr_eq(&self.staging, &version) && finder.undo() => {
                self.staging = Arc::new(());
            }
            Edit::UseKept(version) if Arc::ptr_eq(&self.staging, &version) => {
                return (!finder.kept.is_empty()
                    && finder.kept.len() + finder.reserved <= limit.bytes())
                .then(|| finder.kept.clone());
            }
            Edit::Use(version)
                if Arc::ptr_eq(&self.staging, &version) && finder.kept.is_empty() =>
            {
                let command = preview.command(&self.rows)?;
                return finder.evidence(preview, command, limit).map(|q| q.text);
            }
            _ => {}
        }
        None
    }

    pub(super) fn search_fields(
        &self,
        finder: &Finder,
        id: TabId,
        page: &PageState,
        ctx: &mut ViewContext<TerminalApp>,
        find_tag: String,
        fields: &mut Vec<KeyedView>,
    ) -> Option<(&'static str, bool)> {
        let preview = self.preview.as_ref()?;
        let local = self.is_local();
        let command = preview.command(&self.rows)?;
        let input = finder.input.clone();
        ctx.use_effect(
            "focus output search",
            Arc::as_ptr(&self.ticket),
            move || {
                let _ = input.request_focus();
                None
            },
        );
        let step = |label: &'static str, glyph: &'static str, previous| {
            let ticket = self.ticket.clone();
            let version = self.staging.clone();
            title_tools::button(label)
                .is_enabled(
                    finder.search.mode != Excerpt::Matches
                        && finder.search.position().is_some_and(|(_, n)| n > 1),
                )
                .on_click(ctx.callback(move |_| {
                    event(id, ticket.clone(), Edit::Step(version.clone(), previous))
                }))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(label))
        };
        let ticket = self.ticket.clone();
        let owner = self.ticket.clone();
        let version = self.staging.clone();
        let choices = Excerpt::ALL;
        fields.push(KeyedView::new(
            "find",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    TextBox::new()
                        .element_ref(&finder.input)
                        .automation_id(find_tag)
                        .automation_name(if local {
                            "Search diagnostic text"
                        } else {
                            "Search Open Terminal output"
                        })
                        .placeholder_text("Find in edited output")
                        .text(finder.search.query())
                        .on_text_changed(
                            ctx.callback(move |s| event(id, ticket.clone(), Edit::Query(s))),
                        ),
                    StackPanel::new()
                        .grid_column(1)
                        .orientation(Orientation::Horizontal)
                        .children((
                            step("Previous output match", "\u{e70e}", true),
                            step("Next output match", "\u{e70d}", false),
                        )),
                    ComboBox::new()
                        .grid_column(2)
                        .automation_name(if local {
                            "Diagnostic text excerpt"
                        } else {
                            "Open Terminal excerpt"
                        })
                        .items_source(choices.map(|m| m.label().to_owned()))
                        .selected_index(choices.iter().position(|m| *m == finder.search.mode))
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index.map_or(Message::ControlIdle, |i| {
                                event(id, owner.clone(), Edit::Mode(version.clone(), i))
                            })
                        })),
                )),
        ));
        let quote = finder.evidence(preview, command, page.input_limit);
        let mut status = finder.status(quote.as_ref());
        if quote
            .as_ref()
            .is_some_and(|q| q.skipped && !q.rows.is_empty())
        {
            status.push_str(" · Previously kept lines skipped");
        }
        fields.push(line("matches", status));
        if finder
            .search
            .offer_last_lines(quote.as_ref().is_none_or(|q| q.limited))
        {
            let ticket = self.ticket.clone();
            let version = self.staging.clone();
            fields.push(KeyedView::new(
                "last-lines",
                CheckBox::new()
                    .is_checked(finder.search.last_lines)
                    .on_is_checked_changed(ctx.callback(move |value| {
                        event(id, ticket.clone(), Edit::LastLines(version.clone(), value))
                    }))
                    .content("Show last matching lines"),
            ));
        }
        let action = |label: &'static str, edit: fn(Arc<()>) -> Edit, enabled: bool| {
            let owner = self.ticket.clone();
            let version = self.staging.clone();
            Button::new()
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| event(id, owner.clone(), edit(version.clone()))))
                .content(label)
        };
        let limit = self.collection.room(page.input_limit);
        let collecting = !self.collection.is_empty();
        let kept = !finder.kept.is_empty();
        let has_excerpt = quote.as_ref().is_some_and(|q| !q.rows.is_empty());
        if let Some(quote) = quote {
            if !quote.rows.is_empty() {
                let size = if kept {
                    format!(
                        "Current match · Keep excerpt to include it · {} of {limit} bytes with this addition",
                        finder.kept.len() + SEPARATOR.len() + quote.text.len()
                    )
                } else {
                    format!(
                        "{} of {limit} bytes · Line numbers refer to the edited output",
                        quote.text.len()
                    )
                };
                fields.push(line("size", size));
                fields.push(KeyedView::new(
                    "excerpt",
                    ScrollViewer::new()
                        .max_height(if kept { 140.0 } else { 260.0 })
                        .content(selectable_text(&quote.text, "open-terminal-search-excerpt")),
                ));
                fields.push(KeyedView::new(
                    "stage",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            if kept || collecting {
                                View::empty()
                            } else {
                                action("Use as evidence", Edit::Use, true)
                            },
                            if kept || local {
                                View::empty()
                            } else {
                                action("Keep and browse", Edit::KeepRun, true)
                            },
                            action("Keep excerpt", Edit::KeepExcerpt, true),
                        )),
                ));
            }
        } else if finder.search.position().is_some() {
            if kept {
                fields.push(line("overflow", "This excerpt does not fit alongside the kept lines. Try Line only or undo the last excerpt."));
            } else {
                fields.push(line("overflow", "This excerpt does not fit. Try Line only, or go back to raise the input limit or omit the command."));
            }
        }
        if kept {
            fields.push(line(
                "kept-size",
                format!(
                    "Kept excerpts · {} · {} of {limit} bytes",
                    finder.parts.len(),
                    finder.kept.len()
                ),
            ));
            fields.push(KeyedView::new(
                "kept-preview",
                ScrollViewer::new()
                    .max_height(190.0)
                    .content(selectable_text(&finder.kept, "open-terminal-kept-excerpts")),
            ));
            fields.push(KeyedView::new(
                "kept-actions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        if collecting {
                            View::empty()
                        } else {
                            action(
                                "Use kept excerpts",
                                Edit::UseKept,
                                finder.kept.len() <= limit,
                            )
                        },
                        if local {
                            View::empty()
                        } else {
                            action("Keep and browse", Edit::KeepRun, finder.kept.len() <= limit)
                        },
                        action("Undo last excerpt", Edit::UndoExcerpt, true),
                    )),
            ));
            fields.push(line("discard", "Back or Esc clears the kept excerpts."));
            (!local).then_some(("Save kept Open Terminal excerpts…", true))
        } else {
            (!local).then_some(("Save Open Terminal excerpt…", has_excerpt))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(text: &str) -> Preview {
        Preview::new(
            0,
            Output {
                status: "completed".into(),
                exit_code: Some(1),
                truncated: true,
                text: text.into(),
            },
        )
    }

    #[test]
    fn keeping_context_skips_overlaps_and_undo_releases_only_the_last_rows() {
        let mut finder = Finder::default();
        let mut preview = sample("alpha\none\nshared\nthree\nomega\nfive");
        preview.include_command = true;
        let command = "test job";
        let limit = InputLimit::default();
        finder.search.update(&preview.text, "alpha".into());
        let first = finder.evidence(&preview, command, limit).unwrap().text;
        assert!(finder.keep(&preview, command, limit));
        assert_eq!(finder.kept, first);
        finder.search.update(&preview.text, "shared".into());
        assert!(!finder.keep(&preview, command, limit));
        finder.search.update(&preview.text, "omega".into());
        let next = finder.evidence(&preview, command, limit).unwrap();
        assert!(next.skipped);
        assert_eq!(next.rows, [4, 5, 6]);
        assert!(finder.keep(&preview, command, limit));
        assert_eq!(finder.kept, format!("{first}{SEPARATOR}{}", next.text));
        for once in ["test job", "3: shared", "5: omega", "Open Terminal"] {
            assert_eq!(finder.kept.matches(once).count(), 1);
        }
        assert!(finder.undo());
        assert_eq!(finder.kept, first);
        assert_eq!(
            finder.evidence(&preview, command, limit).unwrap().rows,
            [4, 5, 6]
        );
        assert!(finder.undo());
        assert!(finder.kept.is_empty() && finder.covered.is_empty());
        assert!(!finder.undo());
    }

    #[test]
    fn kept_parts_count_headers_and_separators_against_the_allowance() {
        let limit = InputLimit::CHOICES[0];
        let collect = |extra: usize| {
            let preview = sample(&format!("start\nend 雪{}", "x".repeat(extra)));
            let mut finder = Finder::default();
            finder.search.mode = Excerpt::Matches;
            finder.search.update(&preview.text, "start".into());
            assert!(finder.keep(&preview, "", limit));
            let first = finder.kept.len();
            finder.search.update(&preview.text, "end".into());
            if finder.keep(&preview, "", limit) {
                Some(finder.kept.len())
            } else {
                assert_eq!(finder.kept.len(), first);
                assert_eq!(finder.covered, BTreeSet::from([1]));
                None
            }
        };
        let available = limit.bytes() - collect(0).unwrap();
        assert_eq!(collect(available), Some(limit.bytes()));
        assert_eq!(collect(available + 1), None);
    }

    #[test]
    fn export_follows_the_visible_excerpt_until_a_selection_is_kept() {
        let limit = InputLimit::default();
        let preview = sample("first\nsecret\nnext");
        let mut finder = Finder::default();
        finder.search.mode = Excerpt::Matches;
        assert!(finder.snapshot(&preview, "private", limit).is_none());
        finder.search.update(&preview.text, "first".into());
        let (subject, first) = finder.snapshot(&preview, "private", limit).unwrap();
        assert!(matches!(subject, text_export::Subject::OpenTerminalExcerpt));
        assert!(first.ends_with("1: first"));
        assert!(!first.contains("secret") && !first.contains("private"));
        assert!(finder.keep(&preview, "private", limit));
        finder.search.update(&preview.text, "next".into());
        let (subject, saved) = finder.snapshot(&preview, "private", limit).unwrap();
        assert!(matches!(
            subject,
            text_export::Subject::OpenTerminalExcerpts
        ));
        assert_eq!(saved, first);
        assert!(finder.undo());
        assert!(
            finder
                .snapshot(&preview, "private", limit)
                .unwrap()
                .1
                .ends_with("3: next")
        );
        finder.search.update(&preview.text, "unmatched".into());
        assert!(finder.snapshot(&preview, "private", limit).is_none());
    }

    #[test]
    fn only_explicitly_kept_lines_are_staged_and_stale_actions_are_ignored() {
        let limit = InputLimit::default();
        let preview = sample("start\nprivate\nend");
        let mut finder = Finder::default();
        finder.search.mode = Excerpt::Matches;
        for query in ["end", "start"] {
            finder.search.update(&preview.text, query.into());
            assert!(finder.keep(&preview, "secret command", limit));
        }
        let expected = finder.kept.clone();
        assert!(expected.find("3: end").unwrap() < expected.find("1: start").unwrap());
        assert!(!expected.contains("private") && !expected.contains("secret command"));
        let mut panel = Panel {
            preview: Some(preview),
            finder: Some(finder),
            ..Default::default()
        };
        let stale = panel.staging.clone();
        panel.search_edit(Edit::Query("private".into()), limit);
        panel.search_edit(Edit::UndoExcerpt(stale.clone()), limit);
        assert_eq!(panel.search_edit(Edit::UseKept(stale), limit), None);
        let current = panel.staging.clone();
        assert_eq!(
            panel.search_edit(Edit::UseKept(current.clone()), limit),
            Some(expected)
        );
        panel.search_edit(Edit::UndoExcerpt(current.clone()), limit);
        assert_eq!(panel.search_edit(Edit::UseKept(current), limit), None);
        let saved = panel.staging.clone();
        panel.changed_limit();
        assert_eq!(panel.search_edit(Edit::UseKept(saved), limit), None);
        panel.search_key(AnalysisKey::Close);
        panel.open_search();
        assert!(panel.finder.as_ref().unwrap().kept.is_empty());
    }

    #[test]
    fn only_the_edited_output_and_explicit_command_reach_the_excerpt() {
        let mut preview = sample("original secret");
        preview.earlier = true;
        preview.text = "loading\r\nÉchec masked\rprivate\néchec again".into();
        let mut finder = Finder::default();
        finder.search.mode = Excerpt::Matches;
        finder.search.update(&preview.text, "Échec".into());
        let limit = InputLimit::CHOICES[0];
        let text = finder
            .evidence(&preview, "sensitive command", limit)
            .unwrap()
            .text;
        assert!(
            text.contains("exit 1 · untrusted output · earlier snapshot · earlier output omitted")
        );
        assert!(text.ends_with("2: Échec masked\n4: échec again"));
        for omitted in ["original secret", "private", "sensitive command"] {
            assert!(!text.contains(omitted));
        }
        preview.include_command = true;
        assert!(
            finder
                .evidence(&preview, "test job", limit)
                .unwrap()
                .text
                .contains("\nCommand\ntest job\n")
        );
        assert!(
            finder
                .evidence(&preview, &"x".repeat(limit.bytes()), limit)
                .is_none()
        );
    }

    #[test]
    fn matching_lines_follow_the_allowance_and_mark_partial_output() {
        let preview = sample(&"error 雪\n".repeat(3000));
        let mut finder = Finder::default();
        finder.search.mode = Excerpt::Matches;
        finder.search.update(&preview.text, "error".into());
        let small = InputLimit::CHOICES[0];
        let quote = finder.evidence(&preview, "", small).unwrap();
        assert!(
            finder
                .status(Some(&quote))
                .contains("More matching lines omitted")
        );
        let text = quote.text;
        assert!(text.len() <= small.bytes() && text.len() > 15_000);
        assert!(text.ends_with("[More matching lines omitted]"));
        let text = finder
            .evidence(&preview, "", InputLimit::default())
            .unwrap()
            .text;
        assert!(text.ends_with("3000: error 雪"));
    }

    #[test]
    fn search_is_local_to_one_preview_and_steps_invalidate_stale_buttons() {
        let mut panel = Panel {
            preview: Some(sample("error first\nerror second")),
            ..Default::default()
        };
        let limit = InputLimit::default();
        panel.search_key(AnalysisKey::Find);
        let first = panel.search_number().unwrap();
        let old = panel.staging.clone();
        panel.search_edit(Edit::Query("error".into()), limit);
        panel.search_edit(Edit::Mode(old, 2), limit);
        let queried = panel.staging.clone();
        panel.search_key(AnalysisKey::Previous);
        panel.search_edit(Edit::Step(queried, true), limit);
        assert_eq!(
            panel.finder.as_ref().unwrap().search.position(),
            Some((2, 2))
        );
        let revision = panel.staging.clone();
        panel.search_edit(Edit::Mode(revision.clone(), 2), limit);
        assert!(!Arc::ptr_eq(&revision, &panel.staging));
        let before = panel.staging.clone();
        panel.search_edit(Edit::LastLines(before.clone(), true), limit);
        assert!(!Arc::ptr_eq(&before, &panel.staging));
        panel.search_edit(Edit::LastLines(before, false), limit);
        assert!(panel.finder.as_ref().unwrap().search.last_lines);
        panel.search_key(AnalysisKey::Close);
        assert!(panel.search_number().is_none());
        panel.open_search();
        assert_ne!(panel.search_number(), Some(first));
        assert!(panel.finder.as_ref().unwrap().search.query().is_empty());
        assert_eq!(panel.preview.unwrap().text, "error first\rerror second");
    }
}
