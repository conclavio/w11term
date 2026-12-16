//! Keep the WinUI item collection small even for hosts with thousands of PIDs.
use super::*;

const SIZE: usize = 50;

pub(super) struct Page {
    start: usize,
    // The slice also identifies the exact list that generated a UI callback.
    pub(super) rows: Arc<[usize]>,
}

impl Page {
    pub(super) fn containing(filtered: &[usize], selected: Option<usize>) -> Self {
        let index = selected
            .and_then(|row| filtered.iter().position(|&item| item == row))
            .unwrap_or(0);
        Self::at(filtered, index / SIZE * SIZE)
    }

    fn at(filtered: &[usize], start: usize) -> Self {
        Self {
            start,
            rows: filtered[start..(start + SIZE).min(filtered.len())].into(),
        }
    }

    pub(super) fn select(&self, marker: &Arc<[usize]>, index: usize) -> Option<usize> {
        if !Arc::ptr_eq(marker, &self.rows) {
            return None;
        }
        self.rows.get(index).copied()
    }

    pub(super) fn turn(
        &mut self,
        filtered: &[usize],
        marker: &Arc<[usize]>,
        start: usize,
    ) -> Option<usize> {
        if !Arc::ptr_eq(marker, &self.rows) || self.start.abs_diff(start) != SIZE {
            return None;
        }
        let first = *filtered.get(start)?;
        *self = Self::at(filtered, start);
        Some(first)
    }

    pub(super) fn controls(
        &self,
        total: usize,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        if total <= SIZE {
            return None;
        }
        let button = |direction: &str, glyph: &'static str, start: usize| {
            let name = format!("{direction} comparison page");
            let marker = self.rows.clone();
            title_tools::button(&name)
                .is_enabled(idle && start != self.start && start < total)
                .on_click(
                    ctx.callback(move |_| message(Action::ComparisonPage(marker.clone(), start))),
                )
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(name))
        };
        let first = self.start + 1;
        let last = self.start + self.rows.len();
        Some(KeyedView::new(
            "compare-pages",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(4.0)
                .children((
                    button("Previous", "\u{e76b}", self.start.saturating_sub(SIZE)),
                    TextBlock::new()
                        .vertical_alignment(VerticalAlignment::Center)
                        .text(format!("Rows {first}–{last} of {total}")),
                    button("Next", "\u{e76c}", self.start + SIZE),
                )),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_anchors_the_page_in_filtered_order() {
        let filtered: Vec<_> = (100..203).rev().collect();
        for i in [0, 49, 50, 99, 100, 102] {
            let page = Page::containing(&filtered, Some(filtered[i]));
            assert_eq!(page.start, i / SIZE * SIZE);
            assert_eq!(page.select(&page.rows, i % SIZE), Some(filtered[i]));
            assert!(page.rows.len() <= SIZE);
        }
        assert!(Page::containing(&[], None).rows.is_empty());
        let page = Page::containing(&filtered[49..], Some(filtered[50]));
        assert_eq!(page.start, 0);
        assert_eq!(page.rows[1], filtered[50]);
    }

    #[test]
    fn partial_pages_ignore_retired_buttons_and_selections_even_after_returning() {
        let filtered: Vec<_> = (1..=51).collect();
        let mut page = Page::containing(&filtered, None);
        let first = page.rows.clone();
        assert_eq!(page.turn(&filtered, &first, SIZE), Some(51));
        let last = page.rows.clone();
        assert_eq!(page.select(&first, 0), None);
        assert_eq!(page.select(&last, 1), None);
        assert_eq!(page.turn(&filtered, &last, 2 * SIZE), None);
        assert_eq!(page.turn(&filtered, &last, 0), Some(1));
        assert_eq!(page.turn(&filtered, &first, SIZE), None);
        assert_eq!(page.select(&first, 2), None);
        assert_eq!(page.select(&page.rows, 2), Some(3));
    }
}
