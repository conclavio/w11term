//! Search a frozen, edited Open Terminal snapshot. No credentials or process
//! metadata are indexed, and staging rechecks the visible search revision.
use super::*;
use crate::input::AnalysisKey;
use line_search::{Excerpt, Search};
use openrouter::InputLimit;

#[derive(Default)]
pub(super) struct Finder {
    search: Search,
    input: ElementRef<TextBox>,
}

impl Finder {
    fn evidence(
        &self,
        preview: &Preview,
        command: &str,
        limit: InputLimit,
    ) -> Option<line_search::Quote> {
        let mut header = preview.header(command, None);
        header.push_str(match self.search.mode {
            Excerpt::Matches => "[Matching lines from edited output]\n",
            _ => "[Excerpt from edited output]\n",
        });
        let room = limit.bytes().checked_sub(header.len())?;
        let mut quote = self.search.for_output(&preview.text, room)?;
        header.push_str(&quote.text);
        quote.text = header;
        Some(quote)
    }

    fn status(&self, quote: Option<&line_search::Quote>) -> String {
        if let Some(error) = self.search.error() {
            return error.into();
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
        self.preview.is_some() && self.latest.is_none() && !self.fitted && self.follow.is_none()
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
        self.finder = Some(Finder::default());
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
            Edit::Use(version) if Arc::ptr_eq(&self.staging, &version) => {
                let row = self.rows.get(preview.index)?;
                return finder
                    .evidence(preview, &row.command, limit)
                    .map(|q| q.text);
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
    ) {
        let Some(preview) = &self.preview else {
            return;
        };
        let Some(row) = self.rows.get(preview.index) else {
            return;
        };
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
                        .automation_name("Search Open Terminal output")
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
                        .automation_name("Open Terminal excerpt")
                        .items_source(choices.map(|m| m.label().to_owned()))
                        .selected_index(choices.iter().position(|m| *m == finder.search.mode))
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index.map_or(Message::ControlIdle, |i| {
                                event(id, owner.clone(), Edit::Mode(version.clone(), i))
                            })
                        })),
                )),
        ));
        let quote = finder.evidence(preview, &row.command, page.input_limit);
        fields.push(line("matches", finder.status(quote.as_ref())));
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
        let Some(text) = quote.map(|q| q.text) else {
            if finder.search.position().is_some() {
                fields.push(line("overflow", "This excerpt does not fit. Try Line only, or go back to raise the input limit or omit the command."));
            }
            return;
        };
        let version = self.staging.clone();
        let ticket = self.ticket.clone();
        fields.push(line(
            "size",
            format!(
                "{} of {} bytes · Line numbers refer to the edited output",
                text.len(),
                page.input_limit.bytes()
            ),
        ));
        fields.push(KeyedView::new(
            "excerpt",
            ScrollViewer::new()
                .max_height(260.0)
                .content(selectable_text(&text, "open-terminal-search-excerpt")),
        ));
        fields.push(KeyedView::new(
            "stage",
            Button::new()
                .on_click(
                    ctx.callback(move |_| event(id, ticket.clone(), Edit::Use(version.clone()))),
                )
                .content("Use as evidence"),
        ));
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
