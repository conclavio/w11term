use super::*;
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag};
use url::Url;

mod bounded;
pub(in crate::app) use bounded::pieces as text_pieces;
mod sections;
pub(in crate::app) use sections::Sections;

/// Display the complete, already sanitized text without asking WinUI to
/// measure an arbitrarily large selection in a single control.
pub(in crate::app) fn selectable_text(text: &str, id: &'static str) -> View {
    bounded::plain(text, id, TextWrapping::Wrap, None)
}

pub(in crate::app) fn selectable_heading(text: &str) -> View {
    bounded::plain(text, "", TextWrapping::Wrap, Some(FontWeight::SEMI_BOLD))
}

const MAX_EVENTS: usize = 6_000;
const MAX_DEPTH: usize = 32;
const MAX_COLUMNS: usize = 24;
const MAX_WEB_LINK_BYTES: usize = 2_048;

#[derive(Clone)]
pub enum Action {
    Show(bool),
    Parsed(Arc<()>, Result<Arc<Document>, String>),
    Jump(Arc<()>, usize),
    RevealMatch(Arc<()>),
    SourceLine(Arc<()>, usize),
}

pub(super) type PreviewResult = Result<Arc<Document>, String>;

#[derive(Default)]
pub(super) struct Preview {
    pub(super) shown: bool,
    pub(super) result: Option<PreviewResult>,
    pub(super) parsing: Option<Arc<()>>,
    rendered: std::cell::OnceCell<Rendered>,
    selection: Option<usize>,
}

// Element references belong to this mounted preview, never to the document
// parsed on the background worker.
struct Rendered {
    ticket: Arc<()>,
    top: ElementRef<Grid>,
    matched: Option<ElementRef<Grid>>,
    sections: Sections,
    view: View,
}

const TOP: &str = "Top of file";

impl Preview {
    // A successful reread can replace the document under the same dialog serial.
    pub(super) fn finish_parse(&mut self, ticket: &Arc<()>, result: PreviewResult) -> bool {
        if !self
            .parsing
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, ticket))
        {
            return false;
        }
        self.parsing = None;
        self.result = Some(result);
        true
    }

    pub(super) fn set_shown(&mut self, shown: bool) {
        self.shown = shown;
        if !shown {
            self.rendered.take();
            self.selection = None;
        }
    }

    pub(super) fn outline_picker(
        &self,
        pane: u64,
        generation: u64,
        serial: u64,
        context: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let rendered = self.rendered.get().filter(|r| !r.sections.is_empty())?;
        let ticket = rendered.ticket.clone();
        // Reactor does not support a menu or tooltip inside a ContentDialog.
        Some(
            ComboBox::new()
                .automation_name("Jump to heading")
                .placeholder_text("Jump to heading")
                .width(208.0)
                .items_source(std::iter::once(TOP).chain(rendered.sections.labels()))
                .selected_index(self.selection)
                .on_selection_changed(context.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        Message::Files(FileAction::Markdown(
                            pane,
                            generation,
                            serial,
                            Action::Jump(ticket.clone(), index),
                        ))
                    })
                }))
                .into(),
        )
    }

    pub(super) fn selected_line(&self) -> Option<(&Arc<()>, usize)> {
        let rendered = self.rendered.get()?;
        let line = rendered
            .sections
            .source_line(self.selection?.checked_sub(1)?)?;
        Some((&rendered.ticket, line))
    }

    pub(super) fn jump(&mut self, ticket: &Arc<()>, index: usize) {
        let Some(rendered) = self
            .rendered
            .get()
            .filter(|r| Arc::ptr_eq(&r.ticket, ticket))
        else {
            return;
        };
        let anchor = if index == 0 {
            Some(&rendered.top)
        } else {
            rendered.sections.anchor_at(index - 1)
        };
        if let Some(anchor) = anchor {
            self.selection = Some(index);
            let _ = anchor.request_bring_into_view();
        }
    }

    pub(super) fn reveal_match(&self, ticket: &Arc<()>) {
        if self.selection.is_none()
            && let Some(rendered) = self.rendered.get()
            && Arc::ptr_eq(ticket, &rendered.ticket)
            && let Some(anchor) = &rendered.matched
        {
            let _ = anchor.request_bring_into_view();
        }
    }

    pub(super) fn view(&self, line: Option<NonZeroUsize>, reveal: impl FnOnce(Action)) -> View {
        match &self.result {
            Some(Ok(document)) => self
                .rendered
                .get_or_init(|| {
                    let rendered = document.render(line);
                    // Scroll once, after Reactor binds the new preview's references.
                    if rendered.matched.is_some() {
                        reveal(Action::RevealMatch(rendered.ticket.clone()));
                    }
                    rendered
                })
                .view
                .clone(),
            Some(Err(error)) => TextBlock::new()
                .text(error)
                .text_wrapping(TextWrapping::Wrap)
                .automation_id("sftp-markdown-error")
                .into(),
            None => TextBlock::new().text("Preparing Markdown preview…").into(),
        }
    }
}

pub struct Document {
    blocks: Vec<Node>,
    starts: Vec<BlockStart>,
}

struct BlockStart {
    line: usize,
    byte: usize,
}

type CodeTool<'a> = dyn FnMut(&str, Option<&str>) -> Option<View> + 'a;

enum Node {
    Group(Tag<'static>, Vec<Node>),
    Leaf(Event<'static>),
}

pub(super) fn file_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        ["md", "markdown", "mdown", "mkd"]
            .iter()
            .any(|candidate| extension.eq_ignore_ascii_case(candidate))
    })
}

impl Document {
    pub(in crate::app) fn response(source: &str, tool: &mut CodeTool<'_>) -> Option<View> {
        Self::response_with_headings(source, tool, &mut |_, block| block)
    }

    pub(in crate::app) fn response_with_headings(
        source: &str,
        tool: &mut CodeTool<'_>,
        heading: &mut dyn FnMut(&str, View) -> View,
    ) -> Option<View> {
        Self::response_at(source, tool, heading, None)
    }

    pub(in crate::app) fn response_at(
        source: &str,
        tool: &mut CodeTool<'_>,
        heading: &mut dyn FnMut(&str, View) -> View,
        target: Option<(usize, &ElementRef<Grid>)>,
    ) -> Option<View> {
        let doc = Self::inert_reply(source, target.is_some())?;
        let selected = target.map(|(byte, anchor)| (doc.block_at_byte(byte), anchor));
        Some(block_stack(top_level_blocks(
            &doc.blocks,
            tool,
            |range, title, block| {
                let block = match title {
                    Some(title) => heading(title, block),
                    None => block,
                };
                if let Some((index, anchor)) = selected
                    && range.contains(&index)
                {
                    Grid::new().element_ref(anchor).children((block,))
                } else {
                    block
                }
            },
        )))
    }

    fn block_at_byte(&self, byte: usize) -> usize {
        self.starts
            .partition_point(|start| start.byte <= byte)
            .saturating_sub(1)
    }

    /// The read-only Find view never gets the live command tools.
    pub(in crate::app) fn searchable_reply(
        source: &str,
        mut mark: impl FnMut(usize, View) -> View,
    ) -> Option<View> {
        let doc = Self::inert_reply(source, true)?;
        Some(block_stack(top_level_blocks(
            &doc.blocks,
            &mut |_, _| None,
            |range, _, block| mark(doc.starts[range.start].line, block),
        )))
    }

    fn inert_reply(source: &str, index_lines: bool) -> Option<Self> {
        let mut doc = Self::parse_blocks(source, &TransferCancel::default(), index_lines).ok()?;
        if let [Node::Group(Tag::Paragraph, children)] = doc.blocks.as_slice()
            && children
                .iter()
                .all(|node| matches!(node, Node::Leaf(Event::Text(_))))
        {
            // Keep native text selection and the exact spelling of plain replies.
            return None;
        }
        // Model-generated destinations are untrusted. Keep labels as inert text.
        fn disable_links(nodes: &mut [Node]) {
            for node in nodes {
                if let Node::Group(tag, children) = node {
                    if matches!(tag, Tag::Link { .. }) {
                        *tag = Tag::Paragraph;
                    }
                    disable_links(children);
                }
            }
        }
        disable_links(&mut doc.blocks);
        Some(doc)
    }

    pub(super) fn parse(source: &str, cancel: &TransferCancel) -> Result<Self> {
        Self::parse_blocks(source, cancel, true)
    }

    fn parse_blocks(source: &str, cancel: &TransferCancel, index_lines: bool) -> Result<Self> {
        const COMPLEX: &str =
            "This document is too complex for formatted preview. Use Source to read it.";
        let parser = Parser::new_ext(source, Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS);
        let mut root = Vec::new();
        let mut groups: Vec<(Tag<'static>, Vec<Node>)> = Vec::new();
        let mut starts = Vec::new();
        let (mut last, mut line) = (0, 1);
        for (count, (event, range)) in parser.into_offset_iter().enumerate() {
            ensure!(!cancel.is_cancelled(), "Markdown preview cancelled");
            ensure!(count < MAX_EVENTS, COMPLEX);
            if index_lines && groups.is_empty() {
                // Each top-level group or leaf becomes one entry in root.
                // Match Find in preview's one-based LF lines in a single pass.
                line += source.as_bytes()[last..range.start]
                    .iter()
                    .filter(|&&b| b == b'\n')
                    .count();
                last = range.start;
                starts.push(BlockStart {
                    line,
                    byte: range.start,
                });
            }
            let node = match event {
                Event::Start(tag) => {
                    ensure!(groups.len() < MAX_DEPTH, COMPLEX);
                    if let Tag::Table(columns) = &tag {
                        ensure!(columns.len() <= MAX_COLUMNS, COMPLEX);
                    }
                    groups.push((tag.into_static(), Vec::new()));
                    continue;
                }
                Event::End(_) => {
                    let (tag, children) = groups.pop().context("Could not parse Markdown")?;
                    Node::Group(tag, children)
                }
                event => Node::Leaf(event.into_static()),
            };
            groups
                .last_mut()
                .map_or(&mut root, |(_, nodes)| nodes)
                .push(node);
        }
        Ok(Self {
            blocks: root,
            starts,
        })
    }

    fn block_at(&self, line: NonZeroUsize) -> Option<usize> {
        self.starts
            .partition_point(|start| start.line <= line.get())
            .checked_sub(1)
    }

    fn render(&self, line: Option<NonZeroUsize>) -> Rendered {
        let mut sections = Sections::default();
        let target = line.and_then(|line| self.block_at(line));
        let mut matched = None;
        let blocks = if self.blocks.is_empty() {
            vec![TextBlock::new().text("Empty file").into()]
        } else {
            top_level_blocks(&self.blocks, &mut |_, _| None, |range, title, block| {
                let block = match title {
                    Some(title) => sections.mark_at(
                        title,
                        block,
                        self.starts.get(range.start).map(|start| start.line),
                    ),
                    None => block,
                };
                if target.is_some_and(|index| range.contains(&index)) {
                    let anchor = ElementRef::default();
                    let view = Grid::new().element_ref(&anchor).children((Border::new()
                        .border_brush(Color::rgb(80, 176, 224))
                        .border_thickness(Thickness::new(3.0, 0.0, 0.0, 0.0))
                        .padding(Thickness::new(8.0, 0.0, 0.0, 0.0))
                        .content(block),));
                    matched = Some(anchor);
                    view
                } else {
                    block
                }
            })
        };
        let top = ElementRef::default();
        let view = ScrollViewer::new()
            .automation_name("Rendered Markdown")
            .automation_id("sftp-rendered-markdown")
            .max_height(420.0)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .content(StackPanel::new().children((
                Grid::new().height(1.0).element_ref(&top),
                block_stack(blocks),
            )));
        Rendered {
            ticket: Arc::new(()),
            top,
            matched,
            sections,
            view,
        }
    }
}

fn render_blocks(nodes: &[Node], tool: &mut CodeTool<'_>) -> Vec<View> {
    top_level_blocks(nodes, tool, |_, _, block| block)
}

fn top_level_blocks(
    nodes: &[Node],
    tool: &mut CodeTool<'_>,
    mut finish: impl FnMut(std::ops::Range<usize>, Option<&str>, View) -> View,
) -> Vec<View> {
    let mut blocks = Vec::new();
    let mut start = 0;
    for (position, node) in nodes.iter().enumerate() {
        if let Some(block) = render_block(node, tool) {
            if start < position {
                blocks.push(finish(
                    start..position,
                    None,
                    paragraph(
                        &nodes[start..position],
                        14.0,
                        false,
                        "sftp-markdown-paragraph",
                    ),
                ));
            }
            let title = match node {
                Node::Group(Tag::Heading { .. }, children) => Some(plain(children)),
                _ => None,
            };
            blocks.push(finish(position..position + 1, title.as_deref(), block));
            start = position + 1;
        }
    }
    if start < nodes.len() {
        blocks.push(finish(
            start..nodes.len(),
            None,
            paragraph(&nodes[start..], 14.0, false, "sftp-markdown-paragraph"),
        ));
    }
    blocks
}

fn render_block(node: &Node, tool: &mut CodeTool<'_>) -> Option<View> {
    if matches!(node, Node::Leaf(Event::Rule)) {
        return Some(
            Border::new()
                .height(1.0)
                .background(Color::rgb(120, 120, 120))
                .into(),
        );
    }
    let Node::Group(tag, nodes) = node else {
        return None;
    };
    Some(match tag {
        Tag::Paragraph => paragraph(nodes, 14.0, false, "sftp-markdown-paragraph"),
        Tag::Heading { level, .. } => {
            let size = match level {
                HeadingLevel::H1 => 26.0,
                HeadingLevel::H2 => 22.0,
                HeadingLevel::H3 => 19.0,
                HeadingLevel::H4 => 17.0,
                HeadingLevel::H5 | HeadingLevel::H6 => 15.0,
            };
            paragraph(nodes, size, true, "sftp-markdown-heading")
        }
        Tag::BlockQuote(_) => Border::new()
            .border_brush(Color::rgb(120, 120, 120))
            .border_thickness(Thickness::new(2.0, 0.0, 0.0, 0.0))
            .padding(Thickness::xy(10.0, 2.0))
            .content(block_stack(render_blocks(nodes, tool))),
        Tag::CodeBlock(kind) => code_block(kind, nodes, tool),
        Tag::HtmlBlock => selectable_text(&plain(nodes), "sftp-markdown-literal-html"),
        Tag::List(first) => list(*first, nodes, tool),
        Tag::Table(columns) => table(columns.len(), nodes),
        _ => return None,
    })
}

fn block_stack(blocks: Vec<View>) -> View {
    StackPanel::new().spacing(8.0).keyed_children(
        blocks
            .into_iter()
            .enumerate()
            .map(|(i, block)| KeyedView::new(i.to_string(), block)),
    )
}

fn code_block(kind: &CodeBlockKind<'_>, nodes: &[Node], tool: &mut CodeTool<'_>) -> View {
    let mut blocks = Vec::with_capacity(2);
    let language = match kind {
        CodeBlockKind::Fenced(info) => info.split_whitespace().next(),
        CodeBlockKind::Indented => None,
    };
    // Fences may also carry an arbitrarily long token. Keep the original
    // language for action eligibility, and bound only its single-line label.
    let label = language.map(|s| w11term::diagnostic_text::approval_text_preview(s, 96));
    let text = plain(nodes);
    let code = text.trim_end_matches(['\r', '\n']);
    if !code.trim().is_empty()
        && let Some(action) = tool(code, language)
    {
        blocks.push(
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBlock::new()
                        .font_size(12.0)
                        .vertical_alignment(VerticalAlignment::Center)
                        .text(label.unwrap_or_default()),
                    StackPanel::new().grid_column(1).children((action,)),
                )),
        );
    } else if let Some(label) = label {
        blocks.push(TextBlock::new().font_size(12.0).text(label).into());
    }
    // Keep one tool action for the entire snippet. Exceptionally long
    // lines need a bounded width as well as a bounded height.
    blocks.push(if code.lines().any(|line| line.len() > 1024) {
        selectable_text(code, "sftp-markdown-code")
    } else {
        ScrollViewer::new()
            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Disabled)
            .content(bounded::plain(
                code,
                "sftp-markdown-code",
                TextWrapping::NoWrap,
                None,
            ))
    });
    Border::new()
        .padding(Thickness::xy(10.0, 5.0))
        .border_brush(Color::rgb(120, 120, 120))
        .border_thickness(1.0)
        .content(block_stack(blocks))
}

fn list(first: Option<u64>, nodes: &[Node], tool: &mut CodeTool<'_>) -> View {
    let items = nodes.iter().filter_map(|node| {
        if let Node::Group(Tag::Item, item) = node {
            Some(item)
        } else {
            None
        }
    });
    block_stack(
        items
            .enumerate()
            .map(|(index, item)| {
                let marker = first.map_or_else(
                    || "•".into(),
                    |start| format!("{}.", start.saturating_add(index as u64)),
                );
                Grid::new()
                    .columns([GridLength::Auto, GridLength::STAR])
                    .column_spacing(8.0)
                    .automation_id("sftp-markdown-list-item")
                    .children((
                        TextBlock::new().text(marker).min_width(14.0),
                        Grid::new()
                            .grid_column(1)
                            .children((block_stack(render_blocks(item, tool)),)),
                    ))
            })
            .collect(),
    )
}

fn table(columns: usize, nodes: &[Node]) -> View {
    let rows = nodes.iter().filter_map(|node| {
        let Node::Group(tag, cells) = node else {
            return None;
        };
        let head = matches!(tag, Tag::TableHead);
        if !head && !matches!(tag, Tag::TableRow) {
            return None;
        }
        let cells = cells.iter().enumerate().filter_map(|(column, cell)| {
            let Node::Group(Tag::TableCell, content) = cell else {
                return None;
            };
            let block = Border::new()
                .grid_column(column as i32)
                .padding(Thickness::xy(6.0, 3.0))
                .border_brush(Color::rgb(120, 120, 120))
                .border_thickness(Thickness::new(0.0, 0.0, 1.0, 1.0))
                .content(paragraph(content, 13.0, head, "sftp-markdown-table-cell"));
            Some(KeyedView::new(column.to_string(), block))
        });
        Some(
            Grid::new()
                .columns(vec![GridLength::STAR; columns])
                .keyed_children(cells),
        )
    });
    ScrollViewer::new()
        .automation_id("sftp-markdown-table")
        .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
        .vertical_scroll_bar_visibility(ScrollBarVisibility::Disabled)
        .content(
            StackPanel::new()
                .min_width(columns as f64 * 84.0)
                .keyed_children(
                    rows.enumerate()
                        .map(|(i, row)| KeyedView::new(i.to_string(), row)),
                ),
        )
}

fn paragraph(nodes: &[Node], size: f64, bold: bool, id: &'static str) -> View {
    let mut inlines = Vec::new();
    append_inlines(nodes, bold, false, &mut inlines);
    bounded::rich(inlines, size, id)
}

fn append_inlines(nodes: &[Node], bold: bool, italic: bool, out: &mut Vec<RichTextInline>) {
    let run = |text, bold, italic| {
        RichTextInline::Run(RichTextRun {
            text,
            is_bold: bold,
            is_italic: italic,
            foreground: None,
        })
    };
    for node in nodes {
        match node {
            Node::Group(Tag::Strong, nodes) => append_inlines(nodes, true, italic, out),
            Node::Group(Tag::Emphasis, nodes) => append_inlines(nodes, bold, true, out),
            Node::Group(Tag::Image { .. }, nodes) => {
                let alt = plain(nodes);
                let image = if alt.is_empty() {
                    "[Image]".into()
                } else {
                    format!("[Image: {alt}]")
                };
                out.push(run(image, bold, true));
            }
            Node::Group(Tag::Link { dest_url, .. }, nodes) => {
                if let Some(uri) = web_link(dest_url) {
                    let label = plain(nodes);
                    let show_label =
                        !label.trim().is_empty() && label != dest_url.as_ref() && label != uri;
                    if show_label {
                        append_inlines(nodes, bold, italic, out);
                    }
                    // Isolate the destination's left-to-right display from nearby text.
                    let (start, end) = if show_label {
                        (" \u{2066}(", ")\u{2069}")
                    } else {
                        ("\u{2066}", "\u{2069}")
                    };
                    out.push(run(start.into(), bold, italic));
                    out.push(RichTextInline::Hyperlink(RichTextHyperlink {
                        text: uri.clone(),
                        uri,
                    }));
                    out.push(run(end.into(), bold, italic));
                } else {
                    append_inlines(nodes, bold, italic, out);
                }
            }
            Node::Group(_, nodes) => append_inlines(nodes, bold, italic, out),
            Node::Leaf(Event::Code(code)) => out.push(run(code.to_string(), true, italic)),
            Node::Leaf(Event::HardBreak) => out.push(RichTextInline::LineBreak),
            Node::Leaf(event) => {
                if let Some(text) = event_text(event) {
                    out.push(run(text.to_owned(), bold, italic));
                }
            }
        }
    }
}

fn plain(nodes: &[Node]) -> String {
    fn collect(nodes: &[Node], out: &mut String) {
        for node in nodes {
            match node {
                Node::Group(_, nodes) => collect(nodes, out),
                Node::Leaf(event) => {
                    if let Some(text) = event_text(event) {
                        out.push_str(text);
                    }
                }
            }
        }
    }
    let mut text = String::new();
    collect(nodes, &mut text);
    text
}

fn event_text<'a>(event: &'a Event<'_>) -> Option<&'a str> {
    Some(match event {
        Event::Text(text) | Event::Code(text) | Event::Html(text) | Event::InlineHtml(text) => text,
        Event::SoftBreak => " ",
        Event::HardBreak => "\n",
        Event::TaskListMarker(true) => "☑ ",
        Event::TaskListMarker(false) => "☐ ",
        _ => return None,
    })
}

fn web_link(target: &str) -> Option<String> {
    if target.len() > MAX_WEB_LINK_BYTES {
        return None;
    }
    let (scheme, authority_and_path) = target.split_once("://")?;
    if (!scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https"))
        || authority_and_path.starts_with('/')
        || target.contains('\\')
        || target.contains(char::is_control)
    {
        return None;
    }
    let url = Url::parse(target).ok()?;
    (matches!(url.scheme(), "https" | "http")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str().len() <= MAX_WEB_LINK_BYTES)
        .then(|| url.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_matches_map_to_top_level_blocks_including_whole_fences_and_lists() {
        let source = concat!(
            "\r\n# Heading\r\n\r\nRésumé\r\nsecond line\r\n\r\n",
            "~~~sh\r\n# comment\r\nuname\r\n~~~\r\n\r\n",
            "- one\r\n- two\r\n\r\n---\r\n\r\n",
            "Host | Load\r\n---|---\r\nedge | 1\r\n\r\nLast",
        );
        let doc = Document::parse(source, &TransferCancel::default()).unwrap();
        assert_eq!(
            doc.starts.iter().map(|s| s.line).collect::<Vec<_>>(),
            [2, 4, 7, 12, 15, 17, 21]
        );
        assert_eq!(doc.starts.len(), doc.blocks.len());
        assert_eq!(doc.block_at_byte(source.find("uname").unwrap()), 2);
        assert_eq!(doc.block_at_byte(source.find("Last").unwrap()), 6);
        assert_eq!(doc.block_at(NonZeroUsize::MIN), None);
        for (line, expected) in [(5, 1), (8, 2), (10, 2), (13, 3), (15, 4), (19, 5), (21, 6)] {
            let line = NonZeroUsize::new(line).unwrap();
            assert_eq!(doc.block_at(line), Some(expected));
            assert!(doc.render(Some(line)).matched.is_some());
        }
        assert!(doc.render(None).matched.is_none());
        assert!(
            Document::parse_blocks(source, &TransferCancel::default(), false)
                .unwrap()
                .starts
                .is_empty()
        );
    }

    #[test]
    fn large_ssh_advice_keeps_exactly_one_action_for_each_complete_code_block() {
        let long = "z".repeat(256 * 1024);
        let rows = "echo 雪\n".repeat(400);
        let source = format!("**{long}**\nmore\n\n~~~bash\n{long}\n~~~\n\n~~~sh\n{rows}~~~");
        let mut actions = Vec::new();
        assert!(
            Document::response(&source, &mut |code, lang| {
                actions.push((lang.unwrap().to_owned(), code.to_owned()));
                Some(View::empty())
            })
            .is_some()
        );
        assert_eq!(
            actions,
            [
                ("bash".into(), long),
                ("sh".into(), rows.trim_end().to_owned())
            ]
        );
    }

    #[test]
    fn response_actions_receive_the_displayed_blocks_only() {
        let mut snippets = vec![];
        let source = concat!(
            "Inline `example`.\n\n~~~bash\r\nfirst\r\n  second\r\n\r\n~~~\r\n\r\n",
            "> ~~~\n> nested\n> ~~~\n\n",
            "- item\n\n  ~~~text\n  last\n  ~~~\n\n",
            "~~~\n  \n~~~\n",
        );
        assert!(
            Document::response(source, &mut |code, lang| {
                snippets.push((code.to_owned(), lang.map(str::to_owned)));
                Some(View::empty())
            })
            .is_some()
        );
        assert_eq!(
            snippets,
            [
                ("first\n  second".into(), Some("bash".into())),
                ("nested".into(), None),
                ("last".into(), Some("text".into()))
            ]
        );
        assert!(Document::response("plain response", &mut |_, _| panic!()).is_none());
    }

    #[test]
    fn markdown_uses_commonmark_blocks_and_limits_rendering_work() -> Result<()> {
        let cancel = TransferCancel::default();
        let document = Document::parse(
            "# Title\n\n7. numbered\n   - nested\n\n| Host | Port |\n| --- | --: |\n| alpha | 22 |\n\n```sh\n  echo hello\n```\n",
            &cancel,
        )?;
        assert!(matches!(
            document.blocks[0],
            Node::Group(
                Tag::Heading {
                    level: HeadingLevel::H1,
                    ..
                },
                _
            )
        ));
        assert!(matches!(
            document.blocks[1],
            Node::Group(Tag::List(Some(7)), _)
        ));
        assert!(
            matches!(document.blocks[2], Node::Group(Tag::Table(ref columns), _) if columns.len() == 2)
        );
        let Node::Group(Tag::CodeBlock(CodeBlockKind::Fenced(ref info)), ref code) =
            document.blocks[3]
        else {
            panic!("expected a fenced code block");
        };
        assert_eq!(info.as_ref(), "sh");
        assert_eq!(plain(code), "  echo hello\n");
        assert!(Document::parse(&"foo\n\n".repeat(MAX_EVENTS), &cancel).is_err());
        assert!(file_name("README.MARKDOWN"));
        assert!(!file_name("README.md.backup"));
        Ok(())
    }

    #[test]
    fn only_http_and_https_links_are_interactive_and_markup_is_literal() -> Result<()> {
        let doc = Document::parse(
            "[Documentation](https://example.com/guide) [local](file:///C:/config) \
             [script](<javascript:alert(1)>) ![tracker](https://example.net/pixel) \
             <img src=\"https://example.net/a\">",
            &TransferCancel::default(),
        )?;
        let mut inlines = Vec::new();
        append_inlines(&doc.blocks, false, false, &mut inlines);
        let mut links = Vec::new();
        let mut text = String::new();
        for inline in inlines {
            match inline {
                RichTextInline::Hyperlink(link) => {
                    assert_eq!(link.text, link.uri);
                    links.push(link.uri);
                }
                RichTextInline::Run(run) => text.push_str(&run.text),
                RichTextInline::Action { .. } => panic!("unexpected inline action"),
                RichTextInline::LineBreak => {}
            }
        }
        assert_eq!(links, ["https://example.com/guide"]);
        assert!(text.contains("Documentation"));
        assert!(text.contains("local script [Image: tracker]"));
        assert!(text.contains("<img src=\"https://example.net/a\">"));
        assert_eq!(web_link("https://user@example.com/a"), None);
        assert_eq!(web_link("https:example.com/a"), None);
        assert_eq!(web_link("../README.md"), None);
        Ok(())
    }

    #[test]
    fn autolinks_show_the_canonical_destination_once() -> Result<()> {
        let document = Document::parse(
            "<https://EXAMPLE.com> [](http://example.org)",
            &TransferCancel::default(),
        )?;
        let mut inlines = Vec::new();
        append_inlines(&document.blocks, false, false, &mut inlines);
        let links: Vec<_> = inlines
            .into_iter()
            .filter_map(|inline| match inline {
                RichTextInline::Hyperlink(link) => {
                    assert_eq!(link.text, link.uri);
                    Some(link.uri)
                }
                RichTextInline::Run(run) => {
                    assert!(!run.text.contains("example"));
                    None
                }
                RichTextInline::Action { .. } => panic!("unexpected inline action"),
                RichTextInline::LineBreak => None,
            })
            .collect();
        assert_eq!(links, ["https://example.com/", "http://example.org/"]);
        Ok(())
    }

    #[test]
    fn markdown_bounds_both_the_supplied_and_canonical_url() {
        const PREFIX: &str = "https://example.com/";
        let size = MAX_WEB_LINK_BYTES - PREFIX.len();
        let url = format!("{PREFIX}{}", "a".repeat(size));
        assert_eq!(web_link(&url).as_deref(), Some(url.as_str()));
        assert!(web_link(&format!("{url}a")).is_none());

        let unicode = format!("{PREFIX}{}", "é".repeat(size / 4));
        assert!(unicode.len() <= MAX_WEB_LINK_BYTES);
        assert!(web_link(&unicode).is_none());
    }
}
