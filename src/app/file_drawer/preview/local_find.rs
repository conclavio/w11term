use super::*;
use w11term::sftp::FilenameFilter;

/// Keep the original diagnostic or folder-search selection intact underneath
/// a temporary search of the captured bytes.
pub(super) struct PreviewFind {
    query: String,
    previous_full: bool,
    position: Option<SourcePosition>,
    matches: MatchPreview,
    pub(super) notice: Option<String>,
}

impl PreviewFind {
    fn new(query: String, text: &str, previous_full: bool) -> Self {
        let mut position = None;
        let result = if let Some(number) = query.strip_prefix(':')
            && number.starts_with(|c: char| c.is_ascii_digit())
            && number.bytes().all(|b| b.is_ascii_digit() || b == b':')
            && number.matches(':').count() <= 1
        {
            document_position(number).map(|parsed| {
                position = parsed;
                parsed
                    .and_then(|p| FileTextMatch::at_line(text, p.line))
                    .into_iter()
                    .collect()
            })
        } else {
            // Double the leading colon to find literal strings like :443.
            let literal = if query.starts_with("::") {
                &query[1..]
            } else {
                &query
            };
            FilenameFilter {
                content_query: literal.into(),
                ..Default::default()
            }
            .match_file_text_lines(text)
        };
        let (lines, notice) = match result {
            Ok(lines) if lines.is_empty() && position.is_none() => {
                (lines, Some("No matching lines".into()))
            }
            Ok(lines) => (lines, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        Self {
            query,
            previous_full,
            position,
            matches: MatchPreview { lines, selected: 0 },
            notice,
        }
    }
}

impl EntryPreview {
    pub(super) fn searchable(&self) -> bool {
        self.editable()
            && !self
                .markdown
                .as_ref()
                .is_some_and(|markdown| markdown.shown)
    }

    pub(super) fn current_matches(&self) -> Option<&MatchPreview> {
        self.find
            .as_ref()
            .map(|find| &find.matches)
            .or(self.text_match.as_ref())
    }

    pub(super) fn current_matches_mut(&mut self) -> Option<&mut MatchPreview> {
        self.find
            .as_mut()
            .map(|find| &mut find.matches)
            .or(self.text_match.as_mut())
    }

    pub(super) fn current_position(&self) -> Option<SourcePosition> {
        match &self.find {
            Some(find) => find.position,
            None => self.kind.source_position(),
        }
    }

    pub(super) fn current_line(&self) -> Option<NonZeroUsize> {
        self.current_position().map(|position| position.line)
    }

    pub(super) fn find_bar(
        &self,
        pane: u64,
        generation: u64,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let serial = self.serial;
        let matches = self.current_matches().filter(|_| !self.full_text);
        let nav = |label: &'static str, glyph: &'static str, forward: bool| {
            title_tools::button(label)
                .is_enabled(matches.is_some_and(|hits| {
                    if forward {
                        hits.selected + 1 < hits.lines.len()
                    } else {
                        hits.selected > 0
                    }
                }))
                .on_click(context.callback(move |_| {
                    Message::Files(FileAction::MovePreviewMatch(
                        pane, generation, serial, forward,
                    ))
                }))
                .content(FontIcon::new().glyph(glyph))
        };
        Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Auto])
            .children((
                TextBox::new()
                    .automation_name("Find in preview")
                    .automation_id(crate::input::FILE_PREVIEW_QUERY_TAG)
                    .placeholder_text("Find text, :42 or :42:8")
                    .text(self.find.as_ref().map_or("", |find| &find.query))
                    .on_text_changed(context.callback(move |query| {
                        Message::Files(FileAction::FindInPreview(pane, generation, serial, query))
                    })),
                Border::new().grid_column(1).content(
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .children((
                            nav("Previous match", "\u{e70e}", false),
                            nav("Next match", "\u{e70d}", true),
                        )),
                ),
            ))
    }
}

impl FileDrawer {
    pub(in crate::app::file_drawer) fn text_preview_serial(&self) -> Option<u64> {
        self.preview
            .as_ref()
            .filter(|p| p.searchable())
            .map(|p| p.serial)
    }

    pub(in crate::app::file_drawer) fn find_in_preview(&mut self, serial: u64, query: String) {
        let Some(preview) = self
            .preview
            .as_mut()
            .filter(|p| p.serial == serial && p.searchable())
        else {
            return;
        };
        let Contents::Ready(text) = &preview.content else {
            return;
        };
        if preview.find.as_ref().map_or("", |f| f.query.as_str()) == query {
            return;
        }
        let previous_full = preview
            .find
            .as_ref()
            .map_or(preview.full_text, |f| f.previous_full);
        preview.full_text = query.is_empty() && previous_full;
        preview.find = (!query.is_empty()).then(|| PreviewFind::new(query, text, previous_full));
        preview.source_pin = None;
        preview.view.take();
    }
}
