//! Read-only search of the open analysis. Never index unsubmitted edits, keys,
//! provider settings or unrevealed captures behind a reviewed excerpt.
use super::*;
use crate::input::{AnalysisKey, AnalysisTarget};
use matches::{Find, Hit, snippet};
use w11term::diagnostic_text::approval_multiline_text;

#[derive(Default)]
pub(super) struct Panel {
    ticket: Arc<()>,
    input: ElementRef<TextBox>,
    search: Find,
    body: std::cell::OnceCell<View>,
}

pub enum Action {
    Open(u64, usize),
    Text(Arc<()>, String),
    Step(Arc<()>, bool),
    Close(Arc<()>),
}

fn event(id: TabId, action: Action) -> Message {
    message(super::Action::Find(id, action))
}

#[derive(Clone, Copy)]
enum Part {
    Original,
    Question(usize),
    Attachment(usize),
    Reply(usize),
}

impl Part {
    fn label(self) -> String {
        match self {
            Self::Original => "Original input".to_owned(),
            Self::Question(n) => format!("Question {n}"),
            Self::Attachment(n) => format!("Attachment {n}"),
            Self::Reply(n) => format!("Reply {n}"),
        }
    }
}

impl TerminalApp {
    pub(in crate::app) fn sync_analysis_search(&self) {
        let target = self.tabs.active_id().and_then(|id| {
            let Page::OpenRouter(page) = &self.tabs.get(id)?.page else {
                return None;
            };
            page.search_target(id)
        });
        self.keyboard.set_analysis_search(target);
    }

    pub(in crate::app) fn analysis_search_key(&mut self, target: AnalysisTarget, key: AnalysisKey) {
        if self.tabs.active_id() == Some(target.tab)
            && self.can_open_window_dialog()
            && self.picker.is_none()
            && self.switcher.is_none()
            && let Some(page) = self.openrouter_page(target.tab)
        {
            page.search_key(target, key);
        }
    }
}

impl PageState {
    fn search_target(&self, tab: TabId) -> Option<AnalysisTarget> {
        let open = self.find.is_some();
        (open || (self.loaded && !self.turns.is_empty() && self.conversation_visible())).then_some(
            AnalysisTarget {
                tab,
                sequence: self.sequence,
                open,
            },
        )
    }

    fn search_key(&mut self, target: AnalysisTarget, key: AnalysisKey) {
        if self.search_target(target.tab) != Some(target) {
            return;
        }
        let action = match (key, self.find.as_ref()) {
            (AnalysisKey::Find, None) => Action::Open(target.sequence, self.turns.len()),
            (AnalysisKey::Find, Some(panel)) => {
                let _ = panel.input.request_focus();
                return;
            }
            (AnalysisKey::Close, Some(panel)) => Action::Close(panel.ticket.clone()),
            (AnalysisKey::Next | AnalysisKey::Previous, Some(panel)) => {
                Action::Step(panel.search.revision.clone(), key == AnalysisKey::Next)
            }
            _ => return,
        };
        self.find_action(action);
    }

    fn searchable(&self) -> impl Iterator<Item = (Part, &str)> {
        std::iter::once((Part::Original, self.evidence.as_str())).chain(
            self.turns.iter().enumerate().flat_map(|(i, turn)| {
                let (question, attachment, reply) = turn.parts();
                let n = i + 1;
                [
                    (Part::Question(n), question),
                    (Part::Attachment(n), attachment.map_or("", |item| &**item)),
                    (Part::Reply(n), reply),
                ]
            }),
        )
    }

    pub(super) fn find_action(&mut self, action: Action) {
        if let Action::Open(sequence, count) = action {
            if self.loaded
                && self.conversation_visible()
                && self.sequence == sequence
                && count > 0
                && self.turns.len() == count
            {
                // Retire any queued shortcuts from an earlier search in this tab.
                self.sequence += 1;
                self.review = None;
                self.find = Some(Box::default());
            }
            return;
        }
        let Some(mut panel) = self.find.take() else {
            return;
        };
        let old = panel.search.current().map(Hit::index);
        match action {
            Action::Close(ticket) if Arc::ptr_eq(&ticket, &panel.ticket) => return,
            Action::Text(ticket, text)
                if Arc::ptr_eq(&ticket, &panel.ticket) && text != panel.search.phrase =>
            {
                panel
                    .search
                    .refresh(text, self.searchable().map(|(_, text)| text));
            }
            Action::Step(revision, later) => {
                panel.search.step(&revision, later);
            }
            _ => (),
        }
        if old != panel.search.current().map(Hit::index) {
            panel.body.take();
        }
        self.find = Some(panel);
    }

    pub(super) fn find_button(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
    ) -> View {
        let sequence = self.sequence;
        let count = self.turns.len();
        let name = "Find in analysis";
        title_tools::button(name)
            .grid_column(1)
            .is_enabled(idle)
            .on_click(ctx.callback(move |_| event(id, Action::Open(sequence, count))))
            .content(
                FontIcon::new()
                    .glyph("\u{e721}")
                    .tooltip_with(title_tools::below(name)),
            )
    }
}

impl Panel {
    fn result(&self, page: &PageState) -> (String, View, View) {
        let search = &self.search;
        let Some((hit, (part, text))) = search
            .current()
            .and_then(|hit| Some((hit, page.searchable().nth(hit.index())?)))
        else {
            let status = if search.active() {
                search.error.unwrap_or("No matches in this analysis")
            } else {
                "Search the original input, questions, attachments and replies on this PC."
            };
            return (status.to_owned(), View::empty(), View::empty());
        };
        let line = 1 + text[..hit.span().start].matches('\n').count();
        let label = part.label();
        let status = format!(
            "Match {} of {} · {label} · Line {line}",
            search.at + 1,
            search.hits.len()
        );
        let preview = RichTextBlock::new()
            .automation_id("analysis-match-excerpt")
            .is_text_selection_enabled(true)
            .text_wrapping(TextWrapping::Wrap)
            .paragraphs(RichText::single_paragraph(
                snippet(text, hit)
                    .into_iter()
                    .filter(|run| !run.text.is_empty())
                    .map(|mut run| {
                        run.text = approval_multiline_text(&run.text);
                        RichTextInline::Run(run)
                    }),
            ));
        let body = self.body.get_or_init(|| {
            let content = if matches!(part, Part::Reply(_)) {
                read_only_answer(text)
            } else {
                TextBlock::new()
                    .text(approval_multiline_text(text))
                    .text_wrapping(TextWrapping::Wrap)
                    .is_text_selection_enabled(true)
                    .into()
            };
            StackPanel::new().spacing(10.0).children((
                TextBlock::new()
                    .text(label)
                    .font_weight(FontWeight::SEMI_BOLD),
                content,
            ))
        });
        (status, preview.into(), body.clone())
    }

    pub(super) fn view(
        &self,
        page: &PageState,
        id: TabId,
        ctx: &mut ViewContext<TerminalApp>,
        tag: String,
    ) -> View {
        let input = self.input.clone();
        ctx.use_effect(
            "focus analysis search",
            Arc::as_ptr(&self.ticket),
            move || {
                let _ = input.request_focus();
                None
            },
        );
        let button = |name: &str, glyph: &str, enabled, callback: Callback<()>| {
            title_tools::button(name)
                .is_enabled(enabled)
                .on_click(callback)
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(name)),
                )
        };
        let step = |name: &str, glyph: &str, later| {
            let revision = self.search.revision.clone();
            button(
                name,
                glyph,
                self.search.hits.len() > 1,
                ctx.callback(move |_| event(id, Action::Step(revision.clone(), later))),
            )
        };
        let ticket = self.ticket.clone();
        let close = self.ticket.clone();
        let (status, preview, body) = self.result(page);
        Grid::new()
            .margin(16.0)
            .max_width(900.0)
            .row_spacing(12.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(8.0).children((
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(6.0)
                        .children((
                            TextBox::new()
                                .element_ref(&self.input)
                                .automation_id(tag)
                                .automation_name("Find in analysis")
                                .placeholder_text("Find in analysis · Enter next · Esc close")
                                .text(&self.search.phrase)
                                .on_text_changed(ctx.callback(move |text| {
                                    event(id, Action::Text(ticket.clone(), text))
                                })),
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .grid_column(1)
                                .children((
                                    step("Previous analysis match", "\u{e70e}", false),
                                    step("Next analysis match", "\u{e70d}", true),
                                    button(
                                        "Close analysis search",
                                        "\u{e8bb}",
                                        true,
                                        ctx.callback(move |_| {
                                            event(id, Action::Close(close.clone()))
                                        }),
                                    ),
                                )),
                        )),
                    TextBlock::new()
                        .text(status)
                        .text_wrapping(TextWrapping::Wrap),
                    ScrollViewer::new().max_height(144.0).content(preview),
                )),
                ScrollViewer::new().grid_row(1).content(body),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation() -> PageState {
        let mut page = PageState::default();
        page.loaded = true;
        page.evidence = "Original [io]".into();
        page.question = "unsent [io]".into();
        page.attachment = Some(Attachment::Command("private [io]".into()));
        page.turns.push(Turn {
            question: "Why [IO]?".into(),
            attachment: Some(Attachment::Command("redacted [Io]".into())),
            output: None,
            formatted: Default::default(),
            reply: Reply {
                text: "調査\n[iO] → [io]".into(),
                truncated: false,
                usage: None,
                model: Some("other [io]".into()),
            },
        });
        page
    }

    fn open(page: &mut PageState) -> Arc<()> {
        page.find_action(Action::Open(page.sequence, page.turns.len()));
        page.find.as_ref().unwrap().ticket.clone()
    }

    #[test]
    fn finds_every_occurrence_in_completed_fields_only_and_keeps_drafts() {
        let mut page = conversation();
        let ticket = open(&mut page);
        page.find_action(Action::Text(ticket.clone(), "[io]".into()));
        let find = &page.find.as_ref().unwrap().search;
        assert_eq!(find.at, 4);
        let hits: Vec<_> = find
            .hits
            .iter()
            .map(|hit| {
                let (part, text) = page.searchable().nth(hit.index()).unwrap();
                (part.label(), text[hit.span()].to_owned())
            })
            .collect();
        assert_eq!(
            hits,
            [
                ("Original input".into(), "[io]".into()),
                ("Question 1".into(), "[IO]".into()),
                ("Attachment 1".into(), "[Io]".into()),
                ("Reply 1".into(), "[iO]".into()),
                ("Reply 1".into(), "[io]".into()),
            ]
        );
        let revision = find.revision.clone();
        page.find_action(Action::Step(revision.clone(), true));
        assert_eq!(page.find.as_ref().unwrap().search.at, 0);
        page.find_action(Action::Step(revision, false));
        assert_eq!(page.find.as_ref().unwrap().search.at, 4);
        page.find_action(Action::Close(ticket));
        assert!(page.conversation_visible());
        assert_eq!(page.question, "unsent [io]");
        assert_eq!(page.attachment.as_deref(), Some("private [io]"));
    }

    #[test]
    fn commands_from_a_closed_search_do_not_affect_a_new_search_in_the_same_tab() {
        let mut page = conversation();
        let first = page.search_target(3).unwrap();
        page.search_key(first, AnalysisKey::Find);
        let old = page.search_target(3).unwrap();
        page.search_key(old, AnalysisKey::Close);
        page.search_key(first, AnalysisKey::Find);
        assert!(page.find.is_none());
        let ticket = open(&mut page);
        page.find_action(Action::Text(ticket, "[io]".into()));
        page.search_key(old, AnalysisKey::Previous);
        page.search_key(old, AnalysisKey::Close);
        assert_eq!(page.find.as_ref().unwrap().search.at, 4);
        let current = page.search_target(3).unwrap();
        page.search_key(current, AnalysisKey::Next);
        assert_eq!(page.find.as_ref().unwrap().search.at, 0);
        page.search_key(current, AnalysisKey::Close);
        assert!(page.conversation_visible());
    }

    #[test]
    fn stale_search_events_cannot_move_or_reopen_a_replaced_analysis() {
        let mut page = conversation();
        page.find_action(Action::Open(0, 0));
        assert!(page.find.is_none());
        let ticket = open(&mut page);
        page.find_action(Action::Text(ticket.clone(), "[io]".into()));
        let revision = page.find.as_ref().unwrap().search.revision.clone();
        page.find_action(Action::Close(ticket.clone()));
        let active = open(&mut page);
        page.find_action(Action::Text(active, "io".into()));
        page.find_action(Action::Text(ticket.clone(), "changed".into()));
        page.find_action(Action::Step(revision, true));
        page.find_action(Action::Close(ticket));
        let find = &page.find.as_ref().unwrap().search;
        assert_eq!(find.phrase, "io");
        assert_eq!(find.at, 4);
        page.switch_away();
        page.resume(page.sequence);
        page.find_action(Action::Open(0, 1));
        assert!(page.find.is_none() && page.conversation_visible());
    }
}
