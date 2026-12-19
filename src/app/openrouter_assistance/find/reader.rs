//! Position the analysis reader without reparsing the message on every F3.
use super::*;
use file_drawer::markdown::{Document, text_pieces};

pub(super) struct Body {
    pub(super) view: View,
    positions: Positions,
}

enum Positions {
    // Display escaping preserves newlines but can change UTF-8 offsets.
    Markdown(Targets),
    Plain(Targets),
}

#[derive(Default)]
struct Targets(Vec<(usize, ElementRef<Grid>)>);

impl Targets {
    fn mark(&mut self, start: usize, block: View) -> View {
        let anchor = ElementRef::default();
        let view = Grid::new().element_ref(&anchor).children((block,));
        self.0.push((start, anchor));
        view
    }

    fn at(&self, position: usize) -> Option<ElementRef<Grid>> {
        let end = self.0.partition_point(|(start, _)| *start <= position);
        self.0
            .get(end.saturating_sub(1))
            .map(|(_, anchor)| anchor.clone())
    }
}

impl Body {
    pub(super) fn new(part: Part, text: &str) -> Self {
        let mut targets = Targets::default();
        let reply = matches!(part, Part::Reply(_));
        let (content, positions) = if reply
            && let Some(view) = Document::searchable_reply(&display_safe(text), |line, block| {
                targets.mark(line, block)
            }) {
            (view, Positions::Markdown(targets))
        } else {
            // Streaming text is already display-safe. Keep literal shell paths and tabs.
            let content = plain(text, reply || matches!(part, Part::Stream), &mut targets);
            (content, Positions::Plain(targets))
        };
        let view = StackPanel::new().spacing(10.0).children((
            TextBlock::new()
                .text(part.label())
                .font_weight(FontWeight::SEMI_BOLD),
            content,
        ));
        Self { view, positions }
    }

    pub(super) fn target(&self, byte: usize, line: usize) -> Option<ElementRef<Grid>> {
        match &self.positions {
            Positions::Markdown(blocks) => blocks.at(line),
            Positions::Plain(chunks) => chunks.at(byte),
        }
    }
}

fn plain(text: &str, reply: bool, targets: &mut Targets) -> View {
    // Prefer short groups of whole lines. Limit extra groups for very dense
    // logs and retain the native byte and grapheme limits on long lines.
    let rows = text.matches('\n').count().div_ceil(512).max(12);
    let mut views = Vec::new();
    let mut offset = 0;
    let mut append = |group: &str| {
        for piece in text_pieces(group) {
            let start = offset;
            offset += piece.len();
            // The next native control supplies the line break between groups.
            let line = if offset < text.len() {
                piece.strip_suffix('\n').unwrap_or(piece)
            } else {
                piece
            };
            let safe = if reply {
                display_safe(line)
            } else {
                approval_multiline_text(line)
            };
            views.push(KeyedView::new(
                start,
                targets.mark(start, selectable_text(&safe, "")),
            ));
        }
    };
    let mut start = 0;
    for (i, (newline, _)) in text.match_indices('\n').enumerate() {
        if (i + 1).is_multiple_of(rows) && newline + 1 < text.len() {
            append(&text[start..newline + 1]);
            start = newline + 1;
        }
    }
    append(&text[start..]);
    StackPanel::new().keyed_children(views)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_targets_use_offsets_before_display_escaping_and_wrap_long_lines_safely() {
        let head = "雪\\\t\n".repeat(12);
        let text = format!("{head}first{}\nend", "λ".repeat(6_000));
        let body = Body::new(Part::Original, &text);
        let first = body.target(0, 1).unwrap();
        assert_eq!(first, body.target(head.len() - 1, 12).unwrap());
        let next = body.target(head.len(), 13).unwrap();
        assert_ne!(first, next);
        assert_ne!(next, body.target(head.len() + 10_000, 13).unwrap());
        let Positions::Plain(chunks) = body.positions else {
            panic!("expected plain text")
        };
        assert!(
            chunks
                .0
                .iter()
                .all(|(offset, _)| text.is_char_boundary(*offset))
        );
    }

    #[test]
    fn markup_maps_repeated_lines_to_their_own_block_and_fences_to_one_target() {
        let body = Body::new(
            Part::Reply(1),
            "# Start\n\nRepeat\n\n~~~sh\nRepeat\n~~~\n\nRepeat",
        );
        assert!(matches!(body.positions, Positions::Markdown(_)));
        let first = body.target(0, 3).unwrap();
        let second = body.target(0, 6).unwrap();
        assert_ne!(first, second);
        assert_ne!(second, body.target(0, 9).unwrap());
        assert_eq!(second, body.target(0, 5).unwrap());
        assert_eq!(second, body.target(0, 7).unwrap());
    }
}
