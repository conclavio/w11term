//! Reuse submitted or explicitly pinned questions. Never promote the evidence, answer,
//! attachments, or unsent text of a different draft into the next instruction.
use super::*;
use std::{borrow::Cow, collections::HashSet};
pub(super) mod pins;

const PAGE: usize = 8;

fn wire(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

pub struct Row {
    source: String,
    text: String,
}

impl Row {
    fn new(source: String, text: &str) -> Option<Self> {
        // A question can have been submitted with a larger allowance than
        // the current draft. Only insertion depends on the selected limit.
        if text.len() > openrouter::HARD_INPUT * 2 {
            return None;
        }
        let text = wire(text);
        (text.len() <= openrouter::HARD_INPUT && !text.trim().is_empty()).then(|| Self {
            source,
            text: text.into_owned(),
        })
    }

    fn combined_bytes(&self, draft: &str) -> usize {
        // Count wire bytes without building a second copy for each redraw.
        let normalized = draft.len() - draft.matches("\r\n").count();
        self.text.len() + normalized + if draft.is_empty() { 0 } else { 2 }
    }
}

pub enum Edit {
    Filter(Arc<()>, String),
    Page(Arc<()>, usize),
    Preview(Arc<()>, usize),
    Back(Arc<()>),
    Insert(Arc<()>),
    Close(Arc<()>),
}

pub(in crate::app::openrouter_assistance) struct Picker {
    rows: Vec<Row>,
    pins: Vec<openrouter::questions::Pin>,
    editor: Option<pins::Editor>,
    matches: Vec<usize>,
    query: String,
    page: usize,
    preview: Option<usize>,
    input: Arc<()>,
    ticket: Arc<()>,
}

impl Picker {
    fn new(page: &PageState) -> Self {
        let mut rows = Vec::new();
        let mut collect = |turns: &[Turn], source: &str| {
            rows.extend(
                turns
                    .iter()
                    .rev()
                    .filter_map(|turn| Row::new(source.into(), &turn.question)),
            );
        };
        collect(&page.turns, "This conversation");
        for analysis in &page.recent {
            collect(&analysis.turns, "Recent analysis");
        }
        let mut picker = Self {
            rows,
            pins: Vec::new(),
            editor: None,
            matches: vec![],
            query: String::new(),
            page: 0,
            preview: None,
            input: Arc::new(()),
            ticket: Arc::new(()),
        };
        picker.filter(String::new());
        picker
    }

    pub(super) fn loaded(&mut self, saved: Vec<Row>) {
        self.rows.extend(saved);
        let query = std::mem::take(&mut self.query);
        self.filter(query);
    }

    fn filter(&mut self, text: String) {
        let query = Query::names_and_details(&text);
        let mut ranked: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                // Fuzzy fallback builds a position table for every letter.
                // Larger questions still support literal terms anywhere.
                let fuzzy = row.text.len() <= openrouter::MAX_INPUT;
                query
                    .rank_text_fields(
                        [(row.text.as_str(), fuzzy), (row.source.as_str(), false)].into_iter(),
                    )
                    .map(|rank| (rank, index))
            })
            .collect();
        ranked.sort_by_key(|(rank, _)| *rank);
        // Dedupe after ranking so a saved title can find an already visible question.
        let mut seen = HashSet::new();
        self.matches = ranked
            .into_iter()
            .map(|(_, index)| index)
            .filter(|&i| seen.insert(self.rows[i].text.as_str()))
            .collect();
        self.page = 0;
        self.ticket = Arc::new(());
        self.query = text;
    }

    fn visible(&self) -> &[usize] {
        let start = self.page * PAGE;
        &self.matches[start..self.matches.len().min(start + PAGE)]
    }

    fn composed(&self, draft: &str, limit: openrouter::InputLimit) -> Option<String> {
        let row = self.rows.get(self.preview?)?;
        if row.combined_bytes(draft) > limit.bytes() {
            return None;
        }
        let mut result = wire(draft).into_owned();
        if !result.is_empty() {
            result.push_str("\n\n");
        }
        result.push_str(&row.text);
        Some(result.replace('\n', "\r"))
    }
}

impl PageState {
    pub(super) fn open_questions(
        &mut self,
        id: TabId,
        sequence: u64,
        turns: usize,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        if !self.loaded
            || !self.conversation_visible()
            || sequence != self.sequence
            || turns != self.turns.len()
            || (turns == 0 && matches!(self.task, None | Some(Task::Draft)))
        {
            return;
        }
        self.review = None;
        self.library = Panel::Questions(Box::new(Picker::new(self)));
        let (ticket, _) = self.begin("Reading saved questions…", false);
        run(ctx, id, ticket, move |_| {
            let mut rows = Vec::new();
            let mut errors = vec![];
            let mut read_error = |err: anyhow::Error| {
                errors.push(format!("{err:#}"));
            };
            let pins = openrouter::questions::list()
                .map_err(&mut read_error)
                .unwrap_or_default();
            for item in saved::list().map_err(read_error).unwrap_or_default() {
                let source = format!("Saved · {}", approval_text_preview(&item.title, 96));
                rows.extend(
                    item.transcript
                        .turns
                        .iter()
                        .rev()
                        .filter_map(|turn| Row::new(source.clone(), &turn.question)),
                );
            }
            Ok(Outcome::Library(Change::Questions(rows, pins, errors)))
        });
    }

    pub(super) fn edit_questions(&mut self, edit: Edit) {
        let Panel::Questions(picker) = &mut self.library else {
            return;
        };
        if picker.editor.is_some() {
            return;
        }
        match edit {
            Edit::Filter(input, text)
                if picker.preview.is_none()
                    && Arc::ptr_eq(&input, &picker.input)
                    && picker.query != text =>
            {
                picker.filter(text);
                return;
            }
            Edit::Page(key, page)
                if picker.preview.is_none()
                    && Arc::ptr_eq(&key, &picker.ticket)
                    && page < picker.matches.len().div_ceil(PAGE) =>
            {
                picker.page = page
            }
            Edit::Preview(key, index)
                if picker.preview.is_none()
                    && Arc::ptr_eq(&key, &picker.ticket)
                    && picker.visible().contains(&index) =>
            {
                picker.preview = Some(index)
            }
            Edit::Back(key) if picker.preview.is_some() && Arc::ptr_eq(&key, &picker.ticket) => {
                picker.preview = None;
                picker.input = Arc::new(());
            }
            Edit::Insert(key) if Arc::ptr_eq(&key, &picker.ticket) => {
                let Some(composed) = picker.composed(&self.question, self.input_limit) else {
                    return;
                };
                self.edit_question(composed);
                self.library = Panel::Closed;
                self.status = Some("Question added to your draft. Review before sending.".into());
                return;
            }
            Edit::Close(key) if Arc::ptr_eq(&key, &picker.ticket) => {
                self.library = Panel::Closed;
                self.status = None;
                return;
            }
            _ => return,
        }
        picker.ticket = Arc::new(());
    }
}

impl Picker {
    pub(super) fn fields(
        &self,
        page: &PageState,
        fields: &mut Vec<KeyedView>,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
    ) {
        if let Some(editor) = &self.editor {
            return self.editor_fields(editor, page, fields, id, ctx);
        }
        let idle = page.pending.is_none();
        let button = |label: &str, enabled: bool, action: fn(Arc<()>) -> Edit| {
            let key = self.ticket.clone();
            Button::new()
                .is_enabled(idle && enabled)
                .on_click(ctx.callback(move |_| event(id, Action::Questions(action(key.clone())))))
                .content(label)
        };
        if let Some(index) = self.preview {
            let row = &self.rows[index];
            let required = row.combined_bytes(&page.question);
            let ready = required <= page.input_limit.bytes();
            fields.push(KeyedView::new(
                "origin",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .children((
                        TextBlock::new()
                            .text(&row.source)
                            .text_wrapping(TextWrapping::Wrap)
                            .vertical_alignment(VerticalAlignment::Center),
                        Border::new()
                            .grid_column(1)
                            .content(self.pin_button(page, id, ctx)),
                    )),
            ));
            fields.push(KeyedView::new(
                "body",
                ScrollViewer::new()
                    .max_height(260.0)
                    .content(selectable_text(
                        &w11term::diagnostic_text::approval_multiline_text(&row.text),
                        "analysis-question-preview",
                    )),
            ));
            let choices = openrouter::InputLimit::CHOICES;
            if required > choices[0].bytes() && required <= openrouter::HARD_INPUT {
                fields.push(KeyedView::new(
                    "question-limit",
                    page.input_limit_control(id, ctx, idle),
                ));
            }
            fields.push(line("hint", if !ready {
                if let Some(minimum) = choices.iter().find(|choice| required <= choice.bytes()) {
                    if page.redaction_pending() {
                        "Return to the analysis and apply or cancel the redaction before changing the input limit.".into()
                    } else {
                        format!("The question needs {required} bytes including your draft. Choose {} or more to use it.", minimum.label())
                    }
                } else {
                    "The combined question exceeds 1024 KiB. Shorten your draft before adding it.".into()
                }
            } else if page.question.is_empty() {
                "Only the question will be copied. Check names, paths and arguments before sending.".to_owned()
            } else {
                "This adds the question after your existing text. Your evidence and attachments stay in place.".to_owned()
            }));
            fields.push(KeyedView::new(
                "actions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        button(
                            if page.question.is_empty() {
                                "Use question"
                            } else {
                                "Append to question"
                            },
                            ready,
                            Edit::Insert,
                        ),
                        button("Back to questions", true, Edit::Back),
                        button("Cancel", true, Edit::Close),
                    )),
            ));
            return;
        }
        let input = self.input.clone();
        fields.push(line("scope", "Search pinned and submitted questions on this PC. Use the star to save a reusable question. Preview a result before adding it to your draft."));
        fields.push(KeyedView::new(
            "filter",
            Grid::new()
                .column_spacing(8.0)
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .children((
                    TextBox::new()
                        .automation_name("Search questions")
                        .placeholder_text("Find a question or saved analysis")
                        .text(&self.query)
                        .is_enabled(idle)
                        .on_text_changed(ctx.callback(move |text| {
                            event(id, Action::Questions(Edit::Filter(input.clone(), text)))
                        })),
                    Border::new()
                        .grid_column(1)
                        .content(self.pin_button(page, id, ctx)),
                    Border::new().grid_column(2).content(button(
                        "Back to analysis",
                        true,
                        Edit::Close,
                    )),
                )),
        ));
        if self.matches.is_empty() {
            fields.push(line(
                "empty",
                if self.rows.is_empty() {
                    "No pinned or submitted questions yet"
                } else {
                    "No matching questions"
                },
            ));
            return;
        }
        let pages = self.matches.len().div_ceil(PAGE);
        if pages > 1 {
            let step = |label: &str, target: usize| {
                let key = self.ticket.clone();
                Button::new()
                    .is_enabled(idle && target < pages && target != self.page)
                    .on_click(ctx.callback(move |_| {
                        event(id, Action::Questions(Edit::Page(key.clone(), target)))
                    }))
                    .content(label)
            };
            fields.push(KeyedView::new(
                "pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        step("Previous questions", self.page.saturating_sub(1)),
                        TextBlock::new()
                            .vertical_alignment(VerticalAlignment::Center)
                            .text(format!("{} of {pages}", self.page + 1)),
                        step("Next questions", self.page + 1),
                    )),
            ));
        }
        for &index in self.visible() {
            let row = &self.rows[index];
            let label = approval_text_preview(&row.text, 128);
            let key = self.ticket.clone();
            fields.push(KeyedView::new(
                format!("question-{index}"),
                Button::new()
                    .is_enabled(idle)
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Left)
                    .automation_name(format!("Preview question {label}"))
                    .on_click(ctx.callback(move |_| {
                        event(id, Action::Questions(Edit::Preview(key.clone(), index)))
                    }))
                    .content(
                        StackPanel::new().spacing(3.0).children((
                            TextBlock::new()
                                .text(label)
                                .text_wrapping(TextWrapping::Wrap),
                            TextBlock::new()
                                .text(&row.source)
                                .font_size(12.0)
                                .foreground(Color::rgb(188, 192, 198))
                                .text_wrapping(TextWrapping::Wrap),
                        )),
                    ),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exchange(question: &str) -> Turn {
        Turn {
            output: None,
            question: question.into(),
            attachment: Some(Attachment::Command("never add output".into())),
            reply: Reply {
                text: "never add answer".into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        }
    }

    fn picker(page: &PageState) -> &Picker {
        let Panel::Questions(picker) = &page.library else {
            panic!("picker missing")
        };
        picker
    }

    #[test]
    fn unpinning_restores_the_matching_question_from_history() {
        let mut page = PageState::default();
        page.turns = vec![exchange("shared"), exchange("other")];
        let mut panel = Picker::new(&page);
        panel.sync_pins(vec![openrouter::questions::Pin {
            id: 9,
            name: "Triage".into(),
            text: "shared".into(),
        }]);
        assert_eq!(panel.matches.len(), 2);
        assert_eq!(panel.rows[panel.matches[0]].source, "Pinned · Triage");
        panel.filter("triage".into());
        assert_eq!(panel.matches.len(), 1);
        panel.preview = Some(panel.matches[0]);
        let stale = panel.ticket.clone();
        panel.sync_pins(vec![]);
        assert!(!Arc::ptr_eq(&stale, &panel.ticket));
        assert!(panel.preview.is_none());
        assert_eq!(panel.matches.len(), 2);
        panel.filter("shared".into());
        assert_eq!(panel.rows[panel.matches[0]].source, "This conversation");
    }

    #[test]
    fn questions_stay_separate_from_attachments_drafts_and_model_text() {
        let mut page = PageState::default();
        page.question = "private unsent text".into();
        page.evidence = "don't reuse this".into();
        page.turns = vec![exchange("prior"), exchange("again")];
        page.switch_away();
        page.turns = vec![exchange(""), exchange("   "), exchange("again")];
        page.question = "draft".into();
        let mut panel = Picker::new(&page);
        panel.loaded(vec![Row::new("Saved · Lab".into(), "again").unwrap()]);
        assert_eq!(panel.matches.len(), 2);
        assert_eq!(panel.rows[panel.matches[0]].source, "This conversation");
        panel.filter("^again lab".into());
        assert_eq!(panel.matches.len(), 1);
        assert_eq!(panel.rows[panel.matches[0]].source, "Saved · Lab");
        panel.filter("prior".into());
        assert_eq!(panel.rows[panel.matches[0]].source, "Recent analysis");
        for private in ["private", "output", "answer", "draft", "reuse"] {
            panel.filter(private.into());
            assert!(panel.matches.is_empty());
        }
    }

    #[test]
    fn insertion_checks_the_displayed_row_and_preserves_the_active_draft_and_provider() {
        let mut page = PageState::default();
        page.turns = (0..10)
            .map(|i| exchange(&format!("Question {i}")))
            .collect();
        page.pane = Some((4, 9));
        page.prefs.model = "test/model".into();
        page.evidence = "new evidence".into();
        page.attachment = Some(Attachment::Command("fresh result".into()));
        page.question = "notes".into();
        page.review =
            Some(Review::prepare(Task::Draft, page.prefs.clone(), "before".into()).unwrap());
        page.library = Panel::Questions(Box::new(Picker::new(&page)));
        let ticket = picker(&page).ticket.clone();
        page.edit_questions(Edit::Preview(ticket.clone(), 8));
        assert!(picker(&page).preview.is_none());
        page.edit_questions(Edit::Page(ticket.clone(), 1));
        page.edit_questions(Edit::Preview(ticket, 8));
        assert!(picker(&page).preview.is_none());
        let ticket = picker(&page).ticket.clone();
        page.edit_questions(Edit::Preview(ticket.clone(), 8));
        page.edit_questions(Edit::Insert(ticket));
        assert_eq!(page.question, "notes");
        let ticket = picker(&page).ticket.clone();
        page.edit_questions(Edit::Insert(ticket.clone()));
        page.edit_questions(Edit::Insert(ticket));
        assert!(page.review.is_none() && matches!(page.library, Panel::Closed));
        assert_eq!(page.question, "notes\r\rQuestion 1");
        assert_eq!(page.prefs.model, "test/model");
        assert_eq!(page.pane, Some((4, 9)));
        assert_eq!(page.evidence, "new evidence");
        assert_eq!(page.draft_text(), "fresh result");
    }

    #[test]
    fn oversized_history_stays_searchable_and_requires_the_current_limit_at_insertion() {
        let mut page = PageState::default();
        let body = "é".repeat(openrouter::MAX_INPUT / 2);
        page.turns.push(exchange(&format!("{body} recent-only")));
        page.switch_away();
        page.turns.push(exchange(&format!("{body} current-only")));
        page.question = "existing\r\nnotes".into();
        let mut panel = Picker::new(&page);
        panel.loaded(vec![
            Row::new("Saved · Node".into(), &format!("{body} saved-only")).unwrap(),
        ]);
        for (query, source) in [
            ("recent-only", "Recent analysis"),
            ("saved-only", "Saved · Node"),
            ("current-only", "This conversation"),
        ] {
            panel.filter(query.into());
            assert_eq!(panel.visible().len(), 1);
            assert_eq!(panel.rows[panel.visible()[0]].source, source);
        }
        panel.preview = Some(panel.visible()[0]);
        let ticket = panel.ticket.clone();
        page.library = Panel::Questions(Box::new(panel));
        page.edit_questions(Edit::Insert(ticket.clone()));
        assert_eq!(page.question, "existing\r\nnotes");
        page.change_input_limit(openrouter::InputLimit::CHOICES[3]);
        page.edit_questions(Edit::Insert(ticket));
        assert_eq!(
            page.question,
            format!("existing\rnotes\r\r{body} current-only")
        );
        assert!(matches!(page.library, Panel::Closed) && page.review.is_none());
    }

    #[test]
    fn large_questions_are_checked_after_newline_conversion_and_never_clipped() {
        let body = format!("{}\r\n雪", "x".repeat(openrouter::HARD_INPUT - 4));
        assert!(Row::new("x".into(), &format!("{body}!")).is_none());
        let row = Row::new("x".into(), &body).unwrap();
        assert_eq!(row.combined_bytes(""), openrouter::HARD_INPUT);
        assert_eq!(row.combined_bytes("a\r\nb"), openrouter::HARD_INPUT + 5);
        let mut panel = Picker::new(&PageState::default());
        panel.loaded(vec![row]);
        panel.preview = Some(0);
        let largest = openrouter::InputLimit::CHOICES[4];
        assert_eq!(
            panel.composed("", largest).unwrap(),
            body.replace("\r\n", "\r")
        );
        assert!(panel.composed("a", largest).is_none());
    }

    #[test]
    fn no_truncation_at_the_wire_limit_and_line_endings_are_normalized() {
        let mut panel = Picker::new(&PageState::default());
        panel.loaded(vec![Row::new("x".into(), "雪\r\nx").unwrap()]);
        panel.preview = Some(0);
        assert_eq!(
            panel.composed("", Default::default()).as_deref(),
            Some("雪\rx")
        );
        for limit in openrouter::InputLimit::CHOICES {
            assert_eq!(
                panel
                    .composed(&"a".repeat(limit.bytes() - 7), limit)
                    .unwrap()
                    .len(),
                limit.bytes()
            );
            assert!(
                panel
                    .composed(&"a".repeat(limit.bytes() - 6), limit)
                    .is_none()
            );
        }
    }
}
