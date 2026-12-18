//! Heading labels and anchors shared by remote Markdown and model responses.
use super::*;
use w11term::diagnostic_text::approval_text_preview;

const GROUP: usize = 10;
const MAX_SECTIONS: usize = 100;

#[derive(Default)]
pub(in crate::app) struct Sections {
    headings: Vec<(String, ElementRef<Grid>)>,
}

impl Sections {
    pub(in crate::app) fn is_empty(&self) -> bool {
        self.headings.is_empty()
    }

    pub(super) fn labels(&self) -> impl Iterator<Item = &str> {
        self.headings.iter().map(|(title, _)| title.as_str())
    }

    pub(super) fn anchor_at(&self, index: usize) -> Option<&ElementRef<Grid>> {
        self.headings.get(index).map(|(_, anchor)| anchor)
    }

    pub(in crate::app) fn anchor(&self, label: &str) -> Option<&ElementRef<Grid>> {
        self.headings
            .iter()
            .find(|(title, _)| title == label)
            .map(|(_, anchor)| anchor)
    }

    pub(in crate::app) fn mark(&mut self, title: &str, block: View) -> View {
        if self.headings.len() == MAX_SECTIONS || title.trim().is_empty() {
            return block;
        }
        // Menu callbacks carry labels. Keep even identical or shortened titles
        // distinct, and separate untrusted headings from the fixed actions.
        let title = approval_text_preview(title.trim(), 56);
        let label = format!("{} · {title}", self.headings.len() + 1);
        let anchor = ElementRef::default();
        let block = Grid::new().element_ref(&anchor).children((block,));
        self.headings.push((label, anchor));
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
                .map(|(n, (label, _))| MenuItem::item(first + n, label.clone()));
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
    fn long_and_repeated_headings_are_bounded_and_grouped() {
        let mut outline = Sections::default();
        let title = "λ".repeat(1_000);
        for _ in 0..=MAX_SECTIONS {
            let _ = outline.mark(&title, View::empty());
        }
        assert_eq!(outline.headings.len(), MAX_SECTIONS);
        assert!(outline.headings.iter().all(|(s, _)| s.chars().count() < 65));
        let mut entries = Vec::new();
        outline.append_items(&mut entries);
        assert_eq!(entries.len(), 1 + MAX_SECTIONS / GROUP);
        assert!(
            matches!(entries.last(), Some(MenuItem::Submenu { items, .. }) if items.len() == GROUP)
        );
    }
}
