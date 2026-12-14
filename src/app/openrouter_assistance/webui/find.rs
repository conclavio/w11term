//! Find in the already fetched branch. The server query lives in Panel, never here.
use super::*;

#[derive(Default)]
pub(super) struct Find {
    phrase: String,
    hits: Vec<Hit>,
    at: usize,
    error: Option<&'static str>,
    revision: Arc<()>,
}

// The active branch has at most 512 messages and 512 KiB of input. Keep
// compact offsets even if a single character matches throughout the chat.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    message: u16,
    start: u32,
    bytes: u16,
}

impl Hit {
    pub(super) fn index(self) -> usize {
        self.message as usize
    }

    fn span(self) -> std::ops::Range<usize> {
        let start = self.start as usize;
        start..start + self.bytes as usize
    }
}

pub enum Edit {
    Text(String),
    FromBranches(String),
    Step(Arc<()>, bool),
    Reveal(Arc<()>),
    Quote(Arc<()>, Hit),
}

impl Find {
    pub(super) fn active(&self) -> bool {
        !self.phrase.trim().is_empty()
    }

    pub(super) fn current(&self) -> Option<Hit> {
        self.hits.get(self.at).copied()
    }

    fn refresh(&mut self, phrase: String, messages: &[Quoted]) {
        *self = Self {
            phrase,
            ..Default::default()
        };
        if !self.active() {
            return;
        }
        let pattern = match literal_search(self.phrase.trim()) {
            Ok(pattern) => pattern,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        for (i, item) in messages.iter().enumerate() {
            self.hits
                .extend(pattern.find_iter(&item.text).map(|matched| Hit {
                    message: i as u16,
                    start: matched.start() as u32,
                    bytes: matched.len() as u16,
                }));
        }
        self.at = self.hits.len().saturating_sub(1);
    }
}

impl Reader {
    pub(super) fn find_message(&mut self, edit: Edit) {
        let previous = self.visible();
        match edit {
            Edit::Text(text) if self.find.phrase != text => self.find.refresh(text, &self.messages),
            Edit::FromBranches(text) => self.find.refresh(text, &self.messages),
            Edit::Step(revision, later)
                if Arc::ptr_eq(&revision, &self.find.revision) && self.find.hits.len() > 1 =>
            {
                let n = self.find.hits.len();
                self.find.at = (self.find.at + if later { 1 } else { n - 1 }) % n;
            }
            Edit::Quote(revision, hit)
                if Arc::ptr_eq(&revision, &self.find.revision)
                    && self.find.current() == Some(hit) =>
            {
                self.quote_hit(hit.index(), hit.span());
            }
            Edit::Reveal(revision) if Arc::ptr_eq(&revision, &self.find.revision) => {
                let Some(hit) = self.find.current() else {
                    return;
                };
                self.page = (self.messages.len() - hit.index() - 1) / Self::PER_PAGE;
                self.find = Find::default();
            }
            _ => return,
        }
        let visible = self.visible();
        for i in previous.filter(|i| !visible.contains(i)) {
            self.messages[i].rendered.take();
        }
    }

    pub(super) fn find_fields(
        &self,
        fields: &mut Vec<KeyedView>,
        id: TabId,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) {
        let find = &self.find;
        let ticket = self.ticket.clone();
        let step = |name: &str, glyph: &str, later| {
            let revision = find.revision.clone();
            let ticket = self.ticket.clone();
            title_tools::button(name)
                .is_enabled(idle && find.hits.len() > 1)
                .on_click(ctx.callback(move |_| {
                    event(
                        id,
                        Action::Find(ticket.clone(), Edit::Step(revision.clone(), later)),
                    )
                }))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(name)),
                )
        };
        fields.push(KeyedView::new(
            "find-in-chat",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    TextBox::new()
                        .text(&find.phrase)
                        .is_enabled(idle)
                        .automation_name("Find in this chat")
                        .placeholder_text("Find in this chat · Local search")
                        .on_text_changed(ctx.callback(move |text| {
                            event(id, Action::Find(ticket.clone(), Edit::Text(text)))
                        })),
                    StackPanel::new()
                        .grid_column(1)
                        .orientation(Orientation::Horizontal)
                        .children((
                            step("Previous chat match", "\u{e70e}", false),
                            step("Next chat match", "\u{e70d}", true),
                        )),
                )),
        ));
        if !find.active() {
            return;
        }
        let Some(hit) = find.current() else {
            fields.push(line(
                "find-none",
                find.error.unwrap_or("No matches in this chat"),
            ));
            return;
        };
        let item = &self.messages[hit.index()];
        let excerpt = if passage::bounds(&item.text, hit.span()).is_some() {
            let ticket = self.ticket.clone();
            let revision = find.revision.clone();
            Button::new().style(ButtonStyle::Subtle).grid_column(1).is_enabled(idle)
                .automation_name("Quote excerpt")
                .on_click(ctx.callback(move |_| event(id, Action::Find(ticket.clone(), Edit::Quote(revision.clone(), hit)))))
                .content(TextBlock::new().text("Quote excerpt").tooltip_with(title_tools::below("Check this match and up to two lines on either side. Review all checked messages.")))
        } else {
            View::empty()
        };
        let revision = find.revision.clone();
        let ticket = self.ticket.clone();
        let title = format!(
            "Match {} of {} · Message {} of {}",
            find.at + 1,
            find.hits.len(),
            hit.index() + 1,
            self.messages.len()
        );
        fields.push(KeyedView::new(
            "match-position",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    TextBlock::new()
                        .text(title)
                        .vertical_alignment(VerticalAlignment::Center)
                        .text_wrapping(TextWrapping::Wrap),
                    excerpt,
                    Button::new()
                        .grid_column(2)
                        .style(ButtonStyle::Subtle)
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| {
                            event(
                                id,
                                Action::Find(ticket.clone(), Edit::Reveal(revision.clone())),
                            )
                        }))
                        .content("Show in chat"),
                )),
        ));
        fields.push(KeyedView::new(
            "match-excerpt",
            RichTextBlock::new()
                .automation_id("webui-match-excerpt")
                .is_text_selection_enabled(true)
                .text_wrapping(TextWrapping::Wrap)
                .paragraphs(RichText::single_paragraph(
                    snippet(&item.text, hit)
                        .into_iter()
                        .filter(|run| !run.text.is_empty())
                        .map(RichTextInline::Run),
                )),
        ));
    }
}

fn snippet(text: &str, hit: Hit) -> [RichTextRun; 3] {
    let span = hit.span();
    let before = &text[..span.start];
    let after = &text[span.end..];
    let start = before.char_indices().rev().nth(47).map_or(0, |(i, _)| i);
    let end = after.char_indices().nth(80).map_or(after.len(), |(i, _)| i);
    let left = if start == 0 { "" } else { "…" };
    let right = if end == after.len() { "" } else { "…" };
    [
        RichTextRun::plain(format!("{left}{}", &before[start..])),
        RichTextRun {
            text: text[span].to_owned(),
            is_bold: true,
            foreground: Some(Color::rgb(121, 207, 255)),
            ..Default::default()
        },
        RichTextRun::plain(format!("{}{right}", &after[..end])),
    ]
}

impl Reader {
    fn quote_hit(&mut self, index: usize, span: std::ops::Range<usize>) {
        let Some(body) = passage::around(&self.messages[index].text, span) else {
            return;
        };
        self.messages[index].quote = Quote::Excerpt(body);
        let prior = self.messages[..index]
            .iter()
            .filter(|m| m.included())
            .count();
        self.review_page = Some(prior / Self::PER_PAGE);
        self.ticket = Arc::new(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reader() -> Reader {
        let messages = (0..25)
            .map(|i| api::Message {
                text: match i {
                    0 => "old [iO]".into(),
                    10 => "from the middle".into(),
                    24 => format!("{}[IO] 天 [io]{}", "雪".repeat(100), "é".repeat(100)),
                    _ => "other".into(),
                },
                user: i % 2 == 0,
            })
            .collect();
        Reader::new(
            "title".into(),
            Chat {
                messages,
                omitted: false,
            },
        )
    }

    #[test]
    fn case_insensitive_literal_hits_wrap_and_reveal_the_right_page() {
        let mut reader = reader();
        let initial = reader.quoted();
        reader.find_message(Edit::Text("[io]".into()));
        let revision = reader.find.revision.clone();
        assert_eq!((reader.find.at, reader.find.hits.len()), (2, 3));
        let hit = reader.find.current().unwrap();
        let runs = snippet(&reader.messages[hit.index()].text, hit);
        assert!(runs[0].text.starts_with('…') && runs[2].text.ends_with('…'));
        assert!(runs[1].is_bold && runs[1].text == "[io]");
        reader.find_message(Edit::Step(revision.clone(), true));
        assert_eq!(reader.visible(), 0..1);
        reader.find_message(Edit::Step(revision.clone(), false));
        assert_eq!(reader.visible(), 24..25);
        reader.find_message(Edit::Step(revision.clone(), false));
        assert_eq!(reader.find.at, 1);
        reader.find_message(Edit::Step(revision.clone(), false));
        reader.find_message(Edit::Reveal(revision));
        assert_eq!(reader.page, 2);
        assert_eq!(reader.visible(), 0..1);
        assert!(!reader.find.active());
        assert_eq!(reader.quoted(), initial);
    }

    #[test]
    fn excerpt_requires_the_current_match_and_keeps_other_checked_messages() {
        let mut reader = reader();
        reader.messages[24].text = "first\nsecond\nthird\nfourth\nfirst\nsixth".into();
        reader.find_message(Edit::Text("first".into()));
        let revision = reader.find.revision.clone();
        let last = reader.find.current().unwrap();
        reader.find_message(Edit::Step(revision.clone(), false));
        reader.find_message(Edit::Quote(revision.clone(), last));
        assert!(reader.review_page.is_none());
        let first = reader.find.current().unwrap();
        reader.find_message(Edit::Quote(revision, first));
        assert_eq!(reader.review_page, Some(0));
        let quoted = reader.quoted().unwrap();
        assert_eq!(reader.selection(), (2, quoted.len()));
        assert!(quoted.starts_with("Assistant\nother\n\nUser\n[Excerpt from lines 1–3]"));
        assert!(!quoted.contains("fourth"));
        assert!(reader.messages[24].text.contains("sixth"));
    }

    #[test]
    fn empty_or_stale_results_do_not_navigate_or_change_the_selection() {
        let mut reader = reader();
        reader.page = 1;
        reader.find_message(Edit::Text("[io]".into()));
        let old = reader.find.revision.clone();
        reader.find_message(Edit::Text("missing".into()));
        assert!(reader.visible().is_empty());
        reader.find_message(Edit::Text("雪".repeat(350)));
        assert!(reader.find.error.is_some() && reader.visible().is_empty());
        reader.find_message(Edit::Text("middle".into()));
        reader.find_message(Edit::Reveal(old));
        assert!(reader.find.error.is_none());
        assert_eq!(reader.visible(), 10..11);
        reader.messages[10].quote = Quote::Whole;
        reader.find_message(Edit::Text(String::new()));
        assert_eq!(reader.visible(), 1..13);
        assert!(
            reader
                .quoted()
                .unwrap()
                .starts_with("User\nfrom the middle\n")
        );
        assert_eq!(reader.selection().0, 3);
    }
}
