//! Heading labels and anchors shared by remote Markdown and model responses.
use super::*;
use w11term::diagnostic_text::approval_text_preview;

const GROUP: usize = 10;
const MAX_SECTIONS: usize = 100;

#[derive(Default)]
pub(in crate::app) struct Sections {
    headings: Vec<Heading>,
}

struct Heading {
    label: String,
    anchor: ElementRef<Grid>,
    line: Option<usize>,
}

impl Sections {
    pub(in crate::app) fn is_empty(&self) -> bool {
        self.headings.is_empty()
    }

    pub(super) fn labels(&self) -> impl Iterator<Item = &str> {
        self.headings.iter().map(|h| h.label.as_str())
    }

    pub(super) fn anchor_at(&self, index: usize) -> Option<&ElementRef<Grid>> {
        self.headings.get(index).map(|h| &h.anchor)
    }

    pub(in crate::app) fn anchor(&self, label: &str) -> Option<&ElementRef<Grid>> {
        self.headings
            .iter()
            .find(|h| h.label == label)
            .map(|h| &h.anchor)
    }

    pub(in crate::app) fn mark(&mut self, title: &str, block: View) -> View {
        self.mark_at(title, block, None)
    }

    pub(super) fn source_line(&self, index: usize) -> Option<usize> {
        self.headings.get(index)?.line
    }

    pub(super) fn mark_at(&mut self, title: &str, block: View, line: Option<usize>) -> View {
        if self.headings.len() == MAX_SECTIONS || title.trim().is_empty() {
            return block;
        }
        // Menu callbacks carry labels. Keep even identical or shortened titles
        // distinct, and separate untrusted headings from the fixed actions.
        let title = approval_text_preview(title.trim(), 56);
        let label = format!("{} · {title}", self.headings.len() + 1);
        let anchor = ElementRef::default();
        let block = Grid::new().element_ref(&anchor).children((block,));
        self.headings.push(Heading {
            label,
            anchor,
            line,
        });
        block
    }

    pub(in crate::app) fn append_items(&self, items: &mut Vec<MenuItem>) {
        if !self.headings.is_empty() {
            items.push(MenuItem::separator("sections"));
        }
        for (i, group) in self.headings.chunks(GROUP).enumerate() {
            let first = i * GROUP + 1;
            let entries = group
                .iter()
                .enumerate()
                .map(|(n, h)| MenuItem::item(first + n, h.label.clone()));
            if self.headings.len() <= GROUP {
                items.extend(entries);
            } else {
                let last = first + group.len() - 1;
                items.push(MenuItem::submenu(
                    i,
                    format!("Sections {first}–{last}"),
                    entries,
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rendered_top_level_titles_enter_the_menu_and_each_gets_a_distinct_anchor() {
        let mut outline = Sections::default();
        let text = "# Ask a follow-up\n\n## **Same** [text](https://example.org)\n\n## Same text\n\n> # Quoted\n\n~~~sh\n# Shell comment\n~~~\n\nLast\n----";
        Document::response_with_headings(text, &mut |_, _| None, &mut |title, view| {
            outline.mark(title, view)
        })
        .unwrap();
        let names = outline.labels().collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "1 · Ask a follow-up",
                "2 · Same text",
                "3 · Same text",
                "4 · Last"
            ]
        );
        assert_ne!(outline.anchor_at(1), outline.anchor_at(2));
        assert_eq!(outline.anchor_at(2), outline.anchor("3 · Same text"));
        assert!(outline.anchor_at(4).is_none());
    }

    #[test]
    fn file_headings_point_to_original_lines_after_blank_quoted_and_fenced_headings() {
        let text = concat!(
            "#\r\n\r\n> # Quoted\r\n\r\n~~~sh\r\n# Shell comment\r\n~~~\r\n\r\n",
            "## **Ångström**\r\n\r\nÅngström\r\n---\r\n\r\n# Last",
        );
        let doc = Document::parse(text, &TransferCancel::default()).unwrap();
        let sections = doc.render(None).sections;
        assert_eq!(
            sections.labels().collect::<Vec<_>>(),
            ["1 · Ångström", "2 · Ångström", "3 · Last"]
        );
        assert_eq!(sections.source_line(0), Some(9));
        assert_eq!(sections.source_line(1), Some(11));
        assert_eq!(sections.source_line(2), Some(14));
        assert_eq!(sections.source_line(3), None);
    }

    #[test]
    fn long_and_repeated_headings_are_bounded_and_grouped() {
        let mut outline = Sections::default();
        let title = "λ".repeat(1_000);
        for _ in 0..=MAX_SECTIONS {
            let _ = outline.mark(&title, View::empty());
        }
        assert_eq!(outline.headings.len(), MAX_SECTIONS);
        assert!(
            outline
                .headings
                .iter()
                .all(|h| h.label.chars().count() < 65)
        );
        let mut entries = Vec::new();
        outline.append_items(&mut entries);
        assert_eq!(entries.len(), 1 + MAX_SECTIONS / GROUP);
        assert!(
            matches!(entries.last(), Some(MenuItem::Submenu { items, .. }) if items.len() == GROUP)
        );
    }
}
