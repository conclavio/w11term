//! Read-only search of the open analysis. Never index unsubmitted edits, keys,
//! provider settings or unrevealed captures behind a reviewed excerpt.
use super::*;
use crate::input::{AnalysisFinder, AnalysisKey, AnalysisTarget};
use matches::{Find, Hit, snippet};
use std::borrow::Cow;
use w11term::diagnostic_text::approval_multiline_text;

mod jump;
pub(super) use jump::ReplyJump;
mod reader;

#[derive(Default)]
pub(super) struct Panel {
    ticket: Arc<()>,
    input: ElementRef<TextBox>,
    scope: Scope,
    // A streaming reply is searchable only up to its visible pause point.
    snapshot: Option<String>,
    search: Find,
    body: std::cell::OnceCell<reader::Body>,
}

// Stepping between matches keeps the query revision. Bind the handoff
// to the occurrence the reader selected as well.
#[derive(Clone)]
pub struct Selection {
    revision: Arc<()>,
    at: usize,
}

pub enum Action {
    Open(u64, usize),
    OpenStream(Arc<()>),
    IncludeNewText(Arc<()>, usize),
    FullReply(Selection),
    Text(Arc<()>, String),
    Scope(Arc<()>, Scope),
    Step(Arc<()>, bool),
    ShowReply(Arc<()>, Hit),
    BackToResults(Arc<()>),
    Ask(Arc<()>, Hit),
    Close(Arc<()>),
}

fn event(id: TabId, action: Action) -> Message {
    message(super::Action::Find(id, action))
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Replies,
    Latest,
    Original,
    Questions,
    Attachments,
}

impl Scope {
    fn label(self) -> &'static str {
        match self {
            Self::All => "All content",
            Self::Replies => "Replies",
            Self::Latest => "Latest reply",
            Self::Original => "Original input",
            Self::Questions => "Questions",
            Self::Attachments => "Attachments",
        }
    }

    fn includes(self, part: Part, turns: usize) -> bool {
        if self == Self::Latest {
            return turns > 1 && matches!(part, Part::Reply(n) if n == turns);
        }
        matches!(
            (self, part),
            (Self::All, _)
                | (Self::Original, Part::Original)
                | (Self::Questions, Part::Question(_))
                | (Self::Attachments, Part::Attachment(_))
                | (Self::Replies, Part::Reply(_))
        )
    }
}

#[derive(Clone, Copy)]
enum Part {
    Original,
    Question(usize),
    Attachment(usize),
    Reply(usize),
    Stream,
}

impl Part {
    fn label(self) -> String {
        match self {
            Self::Original => "Original input".to_owned(),
            Self::Question(n) => format!("Question {n}"),
            Self::Attachment(n) => format!("Attachment {n}"),
            Self::Reply(n) => format!("Reply {n}"),
            Self::Stream => "Paused reply".to_owned(),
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
    // Keep Find with its preview, including while reading an interrupted
    // response. Cancel and Resume retire the text and callbacks together.
    fn find_slot(&mut self) -> &mut Option<Box<Panel>> {
        if let Some(preview) = self.pending.as_mut().and_then(|p| p.preview.as_mut()) {
            &mut preview.find
        } else if let Some((_, preview)) = &mut self.paused_reply {
            &mut preview.find
        } else {
            &mut self.find
        }
    }

    pub(super) fn search_target(&self, tab: TabId) -> Option<AnalysisTarget> {
        let finder = if let Some((_, preview)) = self.stream_preview() {
            if preview.visible().is_empty() {
                return None;
            }
            preview.find.as_ref().map(|_| AnalysisFinder::Stream)
        } else if self.find.is_some() {
            Some(AnalysisFinder::Conversation)
        } else if let Some(panel) = &self.terminal_output {
            if self.pending.is_some() || !panel.can_search() {
                return None;
            }
            panel.search_number().map(AnalysisFinder::TerminalOutput)
        } else if self.loaded
            && self.conversation_visible()
            && !self.needs_provider
            && !self.direct.editing()
        {
            let scratchpad = self.scratchpad.search_number();
            if self.turns.is_empty() && scratchpad.is_none() {
                return None;
            }
            scratchpad.map(AnalysisFinder::Scratchpad)
        } else {
            return None;
        };
        Some(AnalysisTarget {
            tab,
            sequence: self.sequence,
            finder,
        })
    }

    pub(super) fn search_key(&mut self, target: AnalysisTarget, key: AnalysisKey) {
        if self.search_target(target.tab) != Some(target) {
            return;
        }
        if let Some(panel) = &mut self.terminal_output {
            panel.search_key(key);
            return;
        }
        if matches!(target.finder, Some(AnalysisFinder::Scratchpad(_))) {
            self.scratchpad_search_key(key);
            return;
        }
        let action = match (key, self.find_slot().as_ref()) {
            (AnalysisKey::Find, None) => match self.stream_preview() {
                Some((ticket, _)) => Action::OpenStream(ticket.clone()),
                None => Action::Open(target.sequence, self.turns.len()),
            },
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

    fn fields(&self) -> impl Iterator<Item = (Part, &str)> {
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

    fn scopes(&self) -> Vec<Scope> {
        [
            Scope::All,
            Scope::Replies,
            Scope::Latest,
            Scope::Original,
            Scope::Questions,
            Scope::Attachments,
        ]
        .into_iter()
        .filter(|scope| {
            *scope == Scope::All
                || self
                    .fields()
                    .any(|(part, text)| scope.includes(part, self.turns.len()) && !text.is_empty())
        })
        .collect()
    }

    fn searchable(&self, scope: Scope) -> impl Iterator<Item = (Part, Cow<'_, str>)> {
        self.fields().map(move |(part, text)| {
            // Keep every field's index stable for the reader and quoted drafts.
            if !scope.includes(part, self.turns.len()) {
                return (part, Cow::Borrowed(""));
            }
            // WinUI edits contain CR, while completed messages normally use LF.
            // The match, preview, line count and excerpt must share byte offsets.
            let text = if text.contains('\r') {
                Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
            } else {
                Cow::Borrowed(text)
            };
            (part, text)
        })
    }

    fn matched_quote(&self, hit: Hit) -> Option<String> {
        let (source, text) = self.searchable(Scope::All).nth(hit.index())?;
        let line = text[..hit.span().start].matches('\n').count() + 1;
        let body = passage::around(&text, hit.span()).unwrap_or_else(|| text.into_owned());
        Some(format!(
            "Earlier w11term analysis · {} · Line {line}\n{body}",
            source.label()
        ))
    }

    pub(super) fn full_reply_search(&self) -> Option<Selection> {
        let (_, preview) = self.paused_reply.as_ref()?;
        if preview.interrupted() {
            return None;
        }
        let search = &preview.find.as_ref()?.search;
        // A second opinion is displayed separately from the current conversation.
        (self.opinion.is_none()
            && !self.turns.is_empty()
            && search.active()
            && search.error.is_none())
        .then(|| Selection {
            revision: search.revision.clone(),
            at: search.at,
        })
    }

    fn search_full_reply(&mut self, selected: &Selection) {
        if !self.full_reply_search().is_some_and(|active| {
            Arc::ptr_eq(&active.revision, &selected.revision) && active.at == selected.at
        }) {
            return;
        }
        let Some((_, preview)) = &self.paused_reply else {
            return;
        };
        let Some(from) = &preview.find else { return };
        let mut panel = Box::new(Panel {
            scope: if self.turns.len() == 1 {
                Scope::Replies
            } else {
                Scope::Latest
            },
            ..Default::default()
        });
        // Build a fresh reader and index from the committed message. Offsets
        // in the normalized prefix identify the exact occurrence, even when
        // more copies of the same phrase arrived while reading.
        panel.refresh(self, from.search.phrase.clone());
        if let Some(selected) = from.search.current()
            && let Some(hit) = panel.search.hits.get(from.search.at)
            && selected.span() == hit.span()
            && let Some((_, text)) = self.searchable(panel.scope).nth(hit.index())
            && from
                .snapshot
                .as_ref()
                .is_some_and(|prefix| text.starts_with(prefix))
        {
            panel.search.at = from.search.at;
        }
        self.paused_reply = None;
        self.sequence += 1;
        self.review = None;
        self.find = Some(panel);
    }

    fn extend_stream_search(&mut self, owner: &Arc<()>, previous_len: usize) {
        let Some(preview) = self.pending.as_mut().and_then(|p| p.preview.as_mut()) else {
            return;
        };
        if !preview.has_buffered_text()
            || preview.visible().len() != previous_len
            || preview
                .find
                .as_ref()
                .is_none_or(|panel| !Arc::ptr_eq(&panel.ticket, owner))
        {
            return;
        }
        preview.include_buffered_text();
        if let Some(panel) = &preview.find {
            let _ = panel.input.request_focus();
        }
    }

    pub(super) fn find_action(&mut self, action: Action) {
        if let Action::BackToResults(revision) = action {
            self.restore_reply_search(&revision);
            return;
        }
        if let Action::IncludeNewText(owner, previous_len) = action {
            self.extend_stream_search(&owner, previous_len);
            return;
        }
        if let Action::FullReply(selected) = action {
            self.search_full_reply(&selected);
            return;
        }
        if let Action::OpenStream(ticket) = action {
            let Some((current, preview)) = self.stream_preview() else {
                return;
            };
            if !Arc::ptr_eq(&ticket, current)
                || preview.visible().is_empty()
                || preview.find.is_some()
            {
                return;
            }
            let snapshot = preview.search_snapshot();
            self.scroll_preview(&ticket, false);
            self.sequence += 1;
            *self.find_slot() = Some(Box::new(Panel {
                snapshot: Some(snapshot),
                ..Default::default()
            }));
            return;
        }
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
                self.anchors.matched = None;
                self.cancel_earlier_jump();
                self.find = Some(Box::default());
            }
            return;
        }
        let Some(mut panel) = self.find_slot().take() else {
            return;
        };
        let old = panel.search.current().map(Hit::index);
        match action {
            Action::Close(ticket) if Arc::ptr_eq(&ticket, &panel.ticket) => return,
            Action::ShowReply(revision, hit)
                if panel.snapshot.is_none()
                    && Arc::ptr_eq(&revision, &panel.search.revision)
                    && panel.search.current() == Some(hit)
                    && self.conversation_visible()
                    && self.show_reply_match(&panel, hit) =>
            {
                return;
            }
            Action::Ask(revision, hit)
                if panel.snapshot.is_none()
                    && Arc::ptr_eq(&revision, &panel.search.revision)
                    && panel.search.current() == Some(hit)
                    && let Some(quote) = self.matched_quote(hit) =>
            {
                self.start_quoted_analysis(quote);
                return;
            }
            Action::Text(ticket, text)
                if Arc::ptr_eq(&ticket, &panel.ticket) && text != panel.search.phrase =>
            {
                panel.refresh(self, text);
            }
            Action::Scope(ticket, scope)
                if panel.snapshot.is_none()
                    && Arc::ptr_eq(&ticket, &panel.ticket)
                    && scope != panel.scope
                    && self.scopes().contains(&scope) =>
            {
                panel.scope = scope;
                let text = std::mem::take(&mut panel.search.phrase);
                panel.refresh(self, text);
            }
            Action::Step(revision, later) => {
                panel.search.step(&revision, later);
            }
            _ => (),
        }
        if old != panel.search.current().map(Hit::index) {
            panel.body.take();
        }
        *self.find_slot() = Some(panel);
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

pub(super) fn stream_button(
    id: TabId,
    ticket: &Arc<()>,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let name = "Find in streaming reply";
    let ticket = ticket.clone();
    title_tools::button(name)
        .grid_column(3)
        .is_enabled(enabled)
        .on_click(ctx.callback(move |_| event(id, Action::OpenStream(ticket.clone()))))
        .content(
            FontIcon::new()
                .glyph("\u{e721}")
                .tooltip_with(title_tools::below(name)),
        )
}

impl Panel {
    pub(super) fn extend_snapshot(&mut self, snapshot: String) {
        let selected = self.search.current();
        let at = self.search.at;
        let phrase = std::mem::take(&mut self.search.phrase);
        self.search.refresh(phrase, [&snapshot]);
        if selected.is_some() && self.search.hits.get(at).copied() == selected {
            self.search.at = at;
        }
        self.snapshot = Some(snapshot);
        self.body.take();
    }

    fn refresh(&mut self, page: &PageState, text: String) {
        if let Some(snapshot) = &self.snapshot {
            self.search.refresh(text, [snapshot]);
        } else {
            self.search
                .refresh(text, page.searchable(self.scope).map(|(_, text)| text));
        }
    }

    fn result(&self, page: &PageState) -> (String, View, View, Option<ElementRef<Grid>>) {
        let search = &self.search;
        let Some((hit, (part, text))) = search.current().and_then(|hit| {
            let field = if let Some(snapshot) = &self.snapshot {
                (Part::Stream, Cow::Borrowed(snapshot.as_str()))
            } else {
                page.searchable(self.scope).nth(hit.index())?
            };
            Some((hit, field))
        }) else {
            let status = if search.active() {
                search.error.unwrap_or(if self.snapshot.is_some() {
                    "No matches in the paused reply"
                } else if self.scope == Scope::All {
                    "No matches in this analysis"
                } else {
                    "No matches in this selection"
                })
            } else if self.snapshot.is_some() {
                "Search the paused reply on this PC. Only the text shown here is included."
            } else {
                "Search this analysis on this PC. Choose which parts to include."
            };
            return (status.to_owned(), View::empty(), View::empty(), None);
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
                snippet(&text, hit)
                    .into_iter()
                    .filter(|run| !run.text.is_empty())
                    .map(|mut run| {
                        if !matches!(part, Part::Stream) {
                            run.text = approval_multiline_text(&run.text);
                        }
                        RichTextInline::Run(run)
                    }),
            ));
        let body = self.body.get_or_init(|| reader::Body::new(part, &text));
        let target = body.target(hit.span().start, line);
        (status, preview.into(), body.view.clone(), target)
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
            (Arc::as_ptr(&self.ticket), self.scope),
            move || {
                let _ = input.request_focus();
                None
            },
        );
        let (status, preview, body, target) = self.result(page);
        if let Some(target) = target {
            // Wait for the matching field to be mounted. Keep manual scrolling
            // intact on unrelated redraws and keyboard focus in Find.
            ctx.use_effect(
                "reveal analysis match",
                (self.search.current(), target.clone()),
                move || {
                    let _ = target.request_bring_into_view();
                    None
                },
            );
        }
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
        let selector = if self.snapshot.is_some() {
            // Keep the same footprint while chunks arrive and after a refresh.
            if let Some(preview) = page.pending.as_ref().and_then(|p| p.preview.as_ref()) {
                let owner = self.ticket.clone();
                let previous_len = preview.visible().len();
                let label = "Search new text";
                Button::new()
                    .automation_name(label)
                    .is_enabled(preview.has_buffered_text())
                    .on_click(ctx.callback(move |_| {
                        event(id, Action::IncludeNewText(owner.clone(), previous_len))
                    }))
                    .content(
                        TextBlock::new()
                            .text(label)
                            .tooltip_with(title_tools::below(
                                "Search the text received so far and keep scrolling paused.",
                            )),
                    )
            } else {
                View::empty()
            }
        } else {
            let scopes = page.scopes();
            let selected = scopes.iter().position(|s| *s == self.scope);
            let owner = self.ticket.clone();
            ComboBox::new()
                .automation_name("Search analysis in")
                .width(144.0)
                .items_source(scopes.iter().map(|s| s.label()).collect::<Vec<_>>())
                .selected_index(selected)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index
                        .and_then(|i| scopes.get(i))
                        .map_or(Message::ControlIdle, |&scope| {
                            event(id, Action::Scope(owner.clone(), scope))
                        })
                }))
                .into()
        };
        let close = self.ticket.clone();
        let show = if self.snapshot.is_none()
            && let Some(hit) = self.search.current()
            && matches!(page.fields().nth(hit.index()), Some((Part::Reply(_), _)))
        {
            let revision = self.search.revision.clone();
            button(
                "Show in reply",
                "\u{e8a7}",
                true,
                ctx.callback(move |_| event(id, Action::ShowReply(revision.clone(), hit))),
            )
        } else {
            View::empty()
        };
        let ask = if self.snapshot.is_none()
            && let Some(hit) = self.search.current()
        {
            let revision = self.search.revision.clone();
            let label = "New analysis from match";
            Button::new()
                .style(ButtonStyle::Subtle)
                .automation_name(label)
                .on_click(ctx.callback(move |_| event(id, Action::Ask(revision.clone(), hit))))
                .content(TextBlock::new().text(label).tooltip_with(title_tools::below(
                    "Start a separate draft with this match and up to two lines on either side. The original stays in Recent analyses."
                )))
        } else {
            View::empty()
        };
        Grid::new()
            .margin(16.0)
            .max_width(self.snapshot.is_none().then_some(900.0))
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
                                    selector,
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
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            TextBlock::new()
                                .text(status)
                                .vertical_alignment(VerticalAlignment::Center)
                                .text_wrapping(TextWrapping::Wrap),
                            StackPanel::new()
                                .grid_column(1)
                                .orientation(Orientation::Horizontal)
                                .children((show, ask)),
                        )),
                    ScrollViewer::new().max_height(144.0).content(preview),
                )),
                ScrollViewer::new()
                    .automation_id("analysis-match-reader")
                    .grid_row(1)
                    .content(body),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_search_includes_final_lines_but_cannot_jump_to_the_previous_turn() {
        let mut page = conversation();
        let (ticket, _) = page.begin("Waiting", true);
        let mut preview = streaming::Preview::default();
        preview.append("check one\r\ncheck two");
        page.pending.as_mut().unwrap().preview = Some(preview);
        page.find_action(Action::OpenStream(ticket.clone()));
        let finder = page.find_slot().as_ref().unwrap().ticket.clone();
        page.find_action(Action::Text(finder.clone(), "check".into()));
        let before = page.find_slot().as_ref().unwrap().search.current().unwrap();
        page.pending
            .as_mut()
            .unwrap()
            .preview
            .as_mut()
            .unwrap()
            .append("\ncheck three");
        page.finish(ticket, Err("Disconnected".into()));
        let panel = page.find_slot().as_ref().unwrap();
        assert_eq!(panel.search.hits.len(), 3);
        assert!(panel.search.current() == Some(before));
        assert_eq!(
            panel.snapshot.as_deref(),
            Some("check one\ncheck two\ncheck three")
        );
        assert!(page.full_reply_search().is_none());
        page.find_action(Action::Close(finder));
        assert!(
            page.stream_preview()
                .unwrap()
                .1
                .visible()
                .ends_with("check three")
        );
        assert_eq!(page.turns.len(), 1);
    }

    #[test]
    fn stream_find_freezes_the_visible_prefix_and_stays_local_after_completion() {
        let mut page = conversation();
        let (ticket, _) = page.begin("Waiting", true);
        let mut preview = streaming::Preview::default();
        assert!(page.search_target(3).is_none());
        preview.append("first 雪\r\nsecond 雪");
        page.pending.as_mut().unwrap().preview = Some(preview);
        let target = page.search_target(3).unwrap();
        page.search_key(target, AnalysisKey::Find);
        let opened = page.search_target(3).unwrap();
        assert_eq!(opened.finder, Some(AnalysisFinder::Stream));
        let panel = page.find_slot().as_ref().unwrap().ticket.clone();
        page.pending
            .as_mut()
            .unwrap()
            .preview
            .as_mut()
            .unwrap()
            .append("\nlate 雪");
        page.find_action(Action::Text(panel.clone(), "雪".into()));
        let result = page.find_slot().as_ref().unwrap();
        assert_eq!(result.snapshot.as_deref(), Some("first 雪\nsecond 雪"));
        assert_eq!(result.search.hits.len(), 2);
        let ask = Action::Ask(
            result.search.revision.clone(),
            result.search.current().unwrap(),
        );
        page.find_action(ask);
        assert!(page.recent.is_empty());
        page.search_key(opened, AnalysisKey::Next);
        assert_eq!(page.find_slot().as_ref().unwrap().search.at, 0);
        let reply = Reply {
            text: "first 雪\r\nsecond 雪\nlate 雪".into(),
            model: None,
            usage: None,
            truncated: false,
        };
        page.finish(ticket.clone(), Ok(Outcome::Reply(reply)));
        assert_eq!(page.turns.len(), 2);
        assert_eq!(page.search_target(3), Some(opened));
        page.search_key(opened, AnalysisKey::Previous);
        assert_eq!(page.find_slot().as_ref().unwrap().search.at, 1);
        page.find_action(Action::Text(panel, "late".into()));
        assert!(page.find_slot().as_ref().unwrap().search.hits.is_empty());
        page.search_key(opened, AnalysisKey::Close);
        assert!(page.stream_preview().is_some());
        page.scroll_preview(&ticket, true);
        assert!(page.conversation_visible());
        assert!(page.turns[1].reply.text.contains("late 雪"));
    }

    fn paused_search(prefix: &str, phrase: &str, full: &str) -> PageState {
        let mut page = conversation();
        let (ticket, _) = page.begin("Waiting", true);
        let mut preview = streaming::Preview::default();
        preview.append(prefix);
        page.pending.as_mut().unwrap().preview = Some(preview);
        page.find_action(Action::OpenStream(ticket.clone()));
        let owner = page.find_slot().as_ref().unwrap().ticket.clone();
        page.find_action(Action::Text(owner, phrase.into()));
        assert!(page.full_reply_search().is_none());
        let reply = Reply {
            text: full.into(),
            model: None,
            usage: None,
            truncated: false,
        };
        page.finish(ticket, Ok(Outcome::Reply(reply)));
        page
    }

    #[test]
    fn full_reply_keeps_the_selected_occurrence_and_only_searches_the_completed_turn() {
        let mut page = paused_search("雪\r\n[IO] [io]", "[io]", "雪\n[IO] [io]\n[io]");
        let opened = page.search_target(3).unwrap();
        let stale = page.full_reply_search().unwrap();
        page.search_key(opened, AnalysisKey::Previous);
        page.find_action(Action::FullReply(stale));
        assert!(page.paused_reply.is_some());
        let selected = page.full_reply_search().unwrap();
        page.find_action(Action::FullReply(selected.clone()));
        assert!(page.paused_reply.is_none());
        page.search_key(opened, AnalysisKey::Close);
        page.find_action(Action::Step(selected.revision, true));
        let panel = page.find.as_ref().unwrap();
        assert!(panel.scope == Scope::Latest && panel.snapshot.is_none());
        assert_eq!(panel.search.phrase, "[io]");
        assert_eq!(panel.search.hits.len(), 3);
        assert_eq!(panel.search.at, 0);
        let hit = panel.search.current().unwrap();
        assert_eq!(hit.index(), 6);
        assert_eq!(hit.span().start, "雪\n".len());
        assert!(
            page.matched_quote(hit)
                .unwrap()
                .contains("Reply 2 · Line 2")
        );
        let owner = panel.ticket.clone();
        page.find_action(Action::Scope(owner, Scope::Replies));
        assert_eq!(page.find.as_ref().unwrap().search.hits.len(), 5);
    }

    #[test]
    fn full_reply_finds_buffered_text_and_does_not_reuse_offsets_after_a_rewrite() {
        let mut page = paused_search("start", "needle", "start needle");
        let selected = page.full_reply_search().unwrap();
        page.find_action(Action::FullReply(selected));
        assert_eq!(page.find.as_ref().unwrap().search.hits.len(), 1);
        let mut page = paused_search("old text", "text", "new text text");
        let selected = page.full_reply_search().unwrap();
        page.find_action(Action::FullReply(selected));
        assert_eq!(page.find.as_ref().unwrap().search.at, 1);
        assert!(
            paused_search("answer", "   ", "answer")
                .full_reply_search()
                .is_none()
        );
    }

    #[test]
    fn one_refresh_extends_find_and_keeps_later_text_buffered() {
        let mut page = conversation();
        let (ticket, _) = page.begin("Waiting", true);
        let mut preview = streaming::Preview::default();
        let prefix = "雪\r\n雪";
        preview.append(prefix);
        page.pending.as_mut().unwrap().preview = Some(preview);
        page.find_action(Action::OpenStream(ticket.clone()));
        let owner = page.find_slot().as_ref().unwrap().ticket.clone();
        page.find_action(Action::Text(owner.clone(), "雪".into()));
        let original = page.find_slot().as_ref().unwrap().search.revision.clone();
        page.find_action(Action::Step(original.clone(), false));
        let append = |page: &mut PageState, delta| {
            page.pending
                .as_mut()
                .unwrap()
                .preview
                .as_mut()
                .unwrap()
                .append(delta);
        };
        append(&mut page, "\r\n雪");
        page.find_action(Action::IncludeNewText(Arc::new(()), prefix.len()));
        assert_eq!(page.stream_preview().unwrap().1.visible(), prefix);
        page.find_action(Action::IncludeNewText(owner.clone(), prefix.len()));
        page.find_action(Action::Step(original, true));
        let result = page.find_slot().as_ref().unwrap();
        assert_eq!(result.search.hits.len(), 3);
        assert_eq!(result.search.at, 0);
        assert_eq!(result.snapshot.as_deref(), Some("雪\n雪\n雪"));
        append(&mut page, " later");
        page.find_action(Action::IncludeNewText(owner.clone(), prefix.len()));
        let preview = page.stream_preview().unwrap().1;
        assert!(preview.has_buffered_text());
        let at = preview.visible().len();
        page.find_action(Action::Text(owner.clone(), "later".into()));
        assert!(
            page.find_slot()
                .as_ref()
                .unwrap()
                .search
                .current()
                .is_none()
        );
        page.find_action(Action::IncludeNewText(owner.clone(), at));
        assert!(
            page.find_slot()
                .as_ref()
                .unwrap()
                .search
                .current()
                .is_some()
        );
        assert!(!page.stream_preview().unwrap().1.has_buffered_text());
        page.scroll_preview(&ticket, true);
        page.find_action(Action::IncludeNewText(owner, at));
        assert!(page.find_slot().is_none());
        append(&mut page, " done");
        assert!(
            page.stream_preview()
                .unwrap()
                .1
                .visible()
                .ends_with(" done")
        );
    }

    #[test]
    fn resuming_the_stream_retires_search_and_its_queued_events() {
        let mut page = conversation();
        let (ticket, _) = page.begin("Waiting", true);
        let mut preview = streaming::Preview::default();
        preview.append("visible");
        page.pending.as_mut().unwrap().preview = Some(preview);
        page.find_action(Action::OpenStream(Arc::new(())));
        assert!(page.find_slot().is_none());
        page.find_action(Action::OpenStream(ticket.clone()));
        let stale = page.search_target(3).unwrap();
        let panel = page.find_slot().as_ref().unwrap().ticket.clone();
        page.scroll_preview(&ticket, true);
        assert!(page.find_slot().is_none());
        page.find_action(Action::OpenStream(ticket.clone()));
        page.search_key(stale, AnalysisKey::Close);
        page.find_action(Action::Text(panel, "stale".into()));
        assert!(page.find_slot().as_ref().unwrap().search.phrase.is_empty());
        page.finish(ticket.clone(), Err("Interrupted".into()));
        page.find_action(Action::OpenStream(ticket.clone()));
        page.scroll_preview(&ticket, true);
        let (reader, preview) = page.stream_preview().unwrap();
        assert!(preview.interrupted());
        assert!(preview.find.as_ref().unwrap().search.phrase.is_empty());
        let reader = reader.clone();
        page.scroll_preview(&reader, true);
        assert!(page.conversation_visible());
        assert!(page.find_slot().is_none());
        assert_eq!(page.turns.len(), 1);
    }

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
    fn returning_to_results_recreates_the_query_at_the_same_occurrence() {
        let mut page = conversation();
        let ticket = open(&mut page);
        page.find_action(Action::Scope(ticket.clone(), Scope::Replies));
        page.find_action(Action::Text(ticket.clone(), "[io]".into()));
        let revision = page.find.as_ref().unwrap().search.revision.clone();
        page.find_action(Action::Step(revision.clone(), true));
        let hit = page.find.as_ref().unwrap().search.current().unwrap();
        page.find_action(Action::ShowReply(revision.clone(), hit));
        page.find_action(Action::BackToResults(Arc::new(())));
        assert!(page.find.is_none());
        page.find_action(Action::BackToResults(revision.clone()));
        let panel = page.find.as_ref().unwrap();
        assert!(!Arc::ptr_eq(&ticket, &panel.ticket));
        assert!(!Arc::ptr_eq(&revision, &panel.search.revision));
        assert!(panel.scope == Scope::Replies);
        assert_eq!(panel.search.phrase, "[io]");
        assert_eq!(panel.search.at, 0);
        assert!(panel.search.current() == Some(hit));
        let next = panel.search.revision.clone();
        page.find_action(Action::ShowReply(next.clone(), hit));
        page.find_action(Action::BackToResults(revision));
        assert!(page.find.is_none());
        page.turns[0].reply.text = "answer replaced".into();
        page.find_action(Action::BackToResults(next));
        assert!(page.find.is_none() && page.anchors.matched.is_none());
    }

    #[test]
    fn opening_a_hit_tracks_the_occurrence_and_preserves_the_draft() {
        let mut page = conversation();
        page.turns.append(&mut conversation().turns);
        let ticket = open(&mut page);
        page.find_action(Action::Text(ticket.clone(), "[io]".into()));
        let search = &page.find.as_ref().unwrap().search;
        let revision = search.revision.clone();
        let stale = search.current().unwrap();
        page.find_action(Action::Step(revision.clone(), true));
        page.find_action(Action::ShowReply(revision.clone(), stale));
        let original = page.find.as_ref().unwrap().search.current().unwrap();
        page.find_action(Action::ShowReply(revision.clone(), original));
        assert!(page.find.is_some() && page.anchors.matched.is_none());
        page.find_action(Action::Scope(ticket, Scope::Replies));
        let search = &page.find.as_ref().unwrap().search;
        let current = search.revision.clone();
        page.find_action(Action::Step(current.clone(), true));
        let hit = page.find.as_ref().unwrap().search.current().unwrap();
        page.find_action(Action::ShowReply(revision, hit));
        assert!(page.find.is_some());
        page.find_action(Action::ShowReply(current, hit));
        assert!(page.find.is_none() && page.expanded.contains(&Section::Earlier));
        assert_eq!(page.reply_jump(0).unwrap().position().0, "調査\n".len());
        assert!(page.reply_jump(1).is_none());
        assert_eq!(page.question, "unsent [io]");
        assert_eq!(page.attachment.as_deref(), Some("private [io]"));
        page.sequence += 1;
        assert!(page.reply_jump(0).is_none());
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
                let (part, text) = page.searchable(Scope::All).nth(hit.index()).unwrap();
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
    fn scopes_keep_original_field_numbers_and_retire_pending_match_actions() {
        let mut page = conversation();
        let ticket = open(&mut page);
        page.find_action(Action::Text(ticket.clone(), "[io]".into()));
        let search = &page.find.as_ref().unwrap().search;
        let stale = Action::Ask(search.revision.clone(), search.current().unwrap());
        for (scope, indices, part) in [
            (Scope::Replies, &[3, 3][..], "Reply 1"),
            (Scope::Questions, &[1], "Question 1"),
            (Scope::Original, &[0], "Original input"),
            (Scope::Attachments, &[2], "Attachment 1"),
            (Scope::All, &[0, 1, 2, 3, 3], "Reply 1"),
        ] {
            page.find_action(Action::Scope(ticket.clone(), scope));
            let panel = page.find.as_ref().unwrap();
            assert!(panel.scope == scope);
            let search = &panel.search;
            assert_eq!(search.phrase, "[io]");
            assert!(
                search
                    .hits
                    .iter()
                    .map(|hit| hit.index())
                    .eq(indices.iter().copied())
            );
            let quote = page.matched_quote(search.current().unwrap()).unwrap();
            assert!(quote.contains(part));
            assert!(panel.result(&page).0.contains(part));
        }
        page.find_action(stale);
        assert!(page.recent.is_empty() && page.find.is_some());
    }

    #[test]
    fn absent_sources_and_unsubmitted_drafts_are_excluded_from_scope_choices() {
        let mut page = conversation();
        page.turns[0].attachment = None;
        page.turns[0].question.clear();
        assert!(page.scopes() == [Scope::All, Scope::Replies, Scope::Original]);
        let ticket = open(&mut page);
        page.find_action(Action::Scope(ticket.clone(), Scope::Attachments));
        assert!(page.find.as_ref().unwrap().scope == Scope::All);
        page.find_action(Action::Scope(ticket.clone(), Scope::Replies));
        page.find_action(Action::Text(ticket.clone(), "Original".into()));
        let panel = page.find.as_ref().unwrap();
        assert_eq!(panel.result(&page).0, "No matches in this selection");
        page.find_action(Action::Close(ticket.clone()));
        open(&mut page);
        page.find_action(Action::Scope(ticket, Scope::Replies));
        assert!(page.find.as_ref().unwrap().scope == Scope::All);
    }

    #[test]
    fn long_search_results_keep_the_original_match_and_refresh_the_displayed_message() {
        let mut page = conversation();
        let prefix = "雪".repeat(80_000);
        page.evidence = format!("{prefix} evidence-needle");
        page.turns[0].question = format!("{}question-needle", "row\r\n".repeat(500));
        page.turns[0].attachment = Some(Attachment::Scratchpad {
            scratchpad: format!("{prefix} scratchpad-needle"),
        });
        let ticket = open(&mut page);
        page.find_action(Action::Text(ticket, "needle".into()));
        for (source, line, expected) in [
            ("Attachment 1", 1, "scratchpad-needle"),
            ("Question 1", 501, "question-needle"),
            ("Original input", 1, "evidence-needle"),
        ] {
            let panel = page.find.as_ref().unwrap();
            assert!(panel.body.get().is_none());
            let (status, _, _, anchor) = panel.result(&page);
            assert!(anchor.is_some());
            assert!(status.ends_with(&format!("{source} · Line {line}")));
            assert!(panel.body.get().is_some());
            let quote = page.matched_quote(panel.search.current().unwrap()).unwrap();
            assert!(quote.contains(expected) && quote.contains("[Earlier text omitted]"));
            assert!(quote.len() < 4096);
            let revision = panel.search.revision.clone();
            page.find_action(Action::Step(revision, false));
        }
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
    fn match_draft_uses_reviewed_rows_across_windows_line_endings_and_preserves_its_source() {
        let mut page = conversation();
        page.evidence = "outside\rone\r\ntwo\n雪 keyword\rthree\rfour\nafter".into();
        page.pane = Some((8, 42));
        page.source_tab = Some(21);
        let ticket = open(&mut page);
        page.find_action(Action::Text(ticket, "KEYWORD".into()));
        let search = &page.find.as_ref().unwrap().search;
        let action = Action::Ask(search.revision.clone(), search.current().unwrap());
        page.find_action(action);
        assert_eq!(
            page.evidence.replace('\r', "\n"),
            concat!(
                "Earlier w11term analysis · Original input · Line 4\n",
                "[Excerpt from lines 2–6]\n[Earlier text omitted]\n",
                "one\ntwo\n雪 keyword\nthree\nfour\n[Later text omitted]"
            )
        );
        assert!(page.task == Some(Task::WebChat) && page.input_edited);
        assert!(page.terminal().is_none() && page.source_tab.is_none() && page.command.is_none());
        assert!(page.turns.is_empty() && page.question.is_empty() && page.attachment.is_none());
        assert!(page.conversation_visible() && page.review.is_none());
        page.resume(page.sequence);
        assert_eq!(page.pane, Some((8, 42)));
        assert_eq!(page.source_tab, Some(21));
        assert_eq!(page.attachment.as_deref(), Some("private [io]"));
        assert_eq!(page.question, "unsent [io]");
        assert_eq!(page.turns.len(), 1);
        assert!(page.evidence.contains("outside"));
    }

    #[test]
    fn only_the_current_match_can_start_a_draft_and_no_permissions_transfer() {
        let mut page = conversation();
        page.linked = Some(link::Destination::Ssh((8, 42)));
        page.link_commands = true;
        let ticket = open(&mut page);
        page.find_action(Action::Text(ticket.clone(), "[io]".into()));
        let search = &page.find.as_ref().unwrap().search;
        let revision = search.revision.clone();
        let old = search.current().unwrap();
        page.find_action(Action::Step(revision.clone(), false));
        page.find_action(Action::Ask(revision.clone(), old));
        assert!(page.recent.is_empty());
        page.find_action(Action::Text(ticket, "[IO]".into()));
        page.find_action(Action::Ask(revision, old));
        assert!(page.recent.is_empty());
        let search = &page.find.as_ref().unwrap().search;
        page.find_action(Action::Ask(
            search.revision.clone(),
            search.current().unwrap(),
        ));
        assert_eq!(
            page.evidence,
            "Earlier w11term analysis · Reply 1 · Line 2\r調査\r[iO] → [io]"
        );
        assert!(!page.link_commands && page.terminal().is_none());
        page.resume(page.sequence);
        assert!(page.bound_to(8, 42) && page.suggestion_pane().is_none());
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
