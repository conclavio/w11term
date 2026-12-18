//! WinUI can fail during layout on a single very long selectable run.
//! Divide only the native view. Source, Markdown parsing, actions and
//! selection budgets still use the complete original text.
use super::*;
use unicode_segmentation::GraphemeCursor;

const BYTES: usize = 4096;
const BREAKS: usize = 128;

// Prefer a complete line, then a grapheme boundary. Always advance even
// for a pathological combining sequence longer than a whole block.
fn boundary(text: &str) -> usize {
    let mut end = text.floor_char_boundary(BYTES.min(text.len()));
    if let Some((i, _)) = text[..end].match_indices(['\n', '\r']).nth(BREAKS - 1) {
        end = i + 1;
    }
    if end == text.len() {
        return end;
    }
    if text[..end].ends_with('\r') && text[end..].starts_with('\n') {
        end -= 1;
    }
    let from = text.ceil_char_boundary(end.saturating_sub(1024));
    if let Some(i) = text[from..end].rfind(['\r', '\n']) {
        return from + i + 1;
    }
    let mut cursor = GraphemeCursor::new(end, text.len(), true);
    if cursor.is_boundary(text, 0) == Ok(false)
        && let Ok(Some(previous)) = cursor.prev_boundary(text, 0)
        && previous > 0
    {
        return previous;
    }
    end
}

pub(in crate::app) fn pieces(mut text: &str) -> impl Iterator<Item = &str> {
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let (part, rest) = text.split_at(boundary(text));
        text = rest;
        done = text.is_empty();
        Some(part)
    })
}

fn stack(views: impl Iterator<Item = View>) -> View {
    let mut views = views.peekable();
    let first = views.next().unwrap_or_else(View::empty);
    if views.peek().is_none() {
        return first;
    }
    StackPanel::new().spacing(0.0).keyed_children(
        std::iter::once(first)
            .chain(views)
            .enumerate()
            .map(|(i, item)| KeyedView::new(i, item)),
    )
}

pub(super) fn plain(
    text: &str,
    id: &'static str,
    wrapping: TextWrapping,
    weight: Option<FontWeight>,
) -> View {
    stack(pieces(text).enumerate().map(|(i, part)| {
        let mut block = TextBlock::new()
            .text(part)
            .font_weight(weight)
            .is_text_selection_enabled(true)
            .text_wrapping(wrapping);
        if i == 0 && !id.is_empty() {
            block = block.automation_id(id);
        }
        block.into()
    }))
}

fn groups(inlines: Vec<RichTextInline>) -> Vec<Vec<RichTextInline>> {
    let mut result = Vec::new();
    let mut group = Vec::new();
    let (mut bytes, mut breaks) = (0, 0);
    let mut push = |item: RichTextInline| {
        let text = match &item {
            RichTextInline::Run(run) => run.text.as_str(),
            RichTextInline::Action { text, .. } => text.as_str(),
            RichTextInline::LineBreak => "\n",
            // web_link already caps supplied and canonical URLs at 2 KiB.
            RichTextInline::Hyperlink(link) => link.text.as_str(),
        };
        let lines = text.matches(['\n', '\r']).count();
        if bytes + text.len() > BYTES || breaks + lines > BREAKS {
            result.push(std::mem::take(&mut group));
            (bytes, breaks) = (0, 0);
        }
        bytes += text.len();
        breaks += lines;
        group.push(item);
    };
    for item in inlines {
        if let RichTextInline::Run(run) = &item
            && boundary(&run.text) < run.text.len()
        {
            for part in pieces(&run.text) {
                push(RichTextInline::Run(RichTextRun {
                    text: part.into(),
                    is_bold: run.is_bold,
                    is_italic: run.is_italic,
                    foreground: run.foreground,
                }));
            }
        } else {
            push(item);
        }
    }
    result.push(group);
    result
}

pub(super) fn rich(inlines: Vec<RichTextInline>, size: f64, id: &'static str) -> View {
    stack(groups(inlines).into_iter().enumerate().map(|(i, group)| {
        let mut block = RichTextBlock::new()
            .font_size(size)
            .text_wrapping(TextWrapping::Wrap)
            .is_text_selection_enabled(true)
            .paragraphs(RichText::single_paragraph(group));
        if i == 0 {
            block = block.automation_id(id);
        }
        block.into()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_pieces_reconstruct_long_lines_crlf_and_unicode_without_clipping() {
        for text in [
            String::new(),
            "z".repeat(256 * 1024),
            "a\r\n\n".repeat(900),
            format!("{}\r\nend", "a".repeat(BYTES - 1)),
            format!("{}e\u{301}nd", "a".repeat(BYTES - 1)),
            format!("a{}雪", "\u{301}".repeat(BYTES)),
        ] {
            let parts = pieces(&text).collect::<Vec<_>>();
            assert_eq!(parts.concat(), text);
            for part in &parts {
                assert!(part.len() <= BYTES);
                assert!(part.matches(['\r', '\n']).count() <= BREAKS);
                assert!(text.is_empty() || !part.is_empty());
            }
            assert!(
                parts
                    .windows(2)
                    .all(|pair| { !(pair[0].ends_with('\r') && pair[1].starts_with('\n')) })
            );
        }
        let text = format!("{}e\u{301}nd", "a".repeat(BYTES - 1));
        assert_eq!(pieces(&text).nth(1), Some("e\u{301}nd"));
    }

    #[test]
    fn rich_groups_bound_aggregate_size_and_keep_styles_links_and_breaks() {
        let text = "世界".repeat(BYTES);
        let link = RichTextHyperlink {
            text: "https://example.org/".into(),
            uri: "https://example.org/".into(),
        };
        let mut source = vec![
            RichTextInline::Run(RichTextRun {
                text: text.clone(),
                is_bold: true,
                is_italic: true,
                foreground: Some(Color::rgb(1, 2, 3)),
            }),
            RichTextInline::Hyperlink(link.clone()),
        ];
        source.extend(std::iter::repeat_n(RichTextInline::LineBreak, BREAKS + 3));
        let mut actual = String::new();
        for group in groups(source) {
            let start = actual.len();
            for item in group {
                match item {
                    RichTextInline::Run(run) => {
                        assert!(run.is_bold && run.is_italic);
                        assert_eq!(run.foreground, Some(Color::rgb(1, 2, 3)));
                        actual.push_str(&run.text);
                    }
                    RichTextInline::Hyperlink(target) => {
                        assert_eq!(target, link);
                        actual.push_str(&target.text);
                    }
                    RichTextInline::Action { .. } => panic!("unexpected inline action"),
                    RichTextInline::LineBreak => actual.push('\n'),
                }
            }
            assert!(actual.len() - start <= BYTES);
            assert!(actual[start..].matches('\n').count() <= BREAKS);
        }
        assert_eq!(
            actual,
            format!("{text}{}{}", link.text, "\n".repeat(BREAKS + 3))
        );
    }
}
