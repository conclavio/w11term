//! Browse a single pane without changing its viewport or dropping the overview.
use super::*;

#[derive(Default)]
pub(super) struct MatchList {
    rows: Vec<Row>,
    selected: usize,
}

impl MatchList {
    pub(super) fn select(&mut self, index: usize) -> bool {
        if let Some(i) = self.rows.iter().position(|row| row.anchor.index() == index) {
            self.selected = i;
            return true;
        }
        false
    }

    pub(super) fn load(
        &mut self,
        pane: &Row,
        hits: Vec<(String, PaneSearchAnchor)>,
        index: usize,
    ) -> bool {
        self.rows = hits
            .into_iter()
            .map(|(excerpt, anchor)| Row {
                pane: pane.pane,
                window: pane.window,
                order: pane.order,
                caption: pane.caption.clone(),
                excerpt,
                total: pane.total,
                truncated: pane.truncated,
                anchor,
            })
            .collect();
        self.select(index)
    }

    pub(super) fn status(&self, focused: bool) -> String {
        let Some(row) = self.rows.get(self.selected) else {
            return "Loading matches…".into();
        };
        let more = if row.truncated { "+" } else { "" };
        let back = if focused {
            "closes the list"
        } else {
            "returns to panes"
        };
        format!(
            "Pane {} · {}{more} matches · Esc {back}",
            row.pane, row.total
        )
    }
}

impl Picker {
    pub(super) fn text_selection(&self) -> Option<&Row> {
        if let Some(list) = &self.text.list {
            list.rows.get(list.selected)
        } else {
            self.text.rows.get(self.selected)
        }
    }

    // Rows in memory, local selection, absolute first index and full count.
    pub(super) fn text_page(&self) -> (&[Row], usize, usize, usize) {
        if let Some(list) = &self.text.list {
            let row = list.rows.first();
            (
                &list.rows,
                list.selected,
                row.map_or(0, |r| r.anchor.index()),
                row.map_or(0, |r| r.total),
            )
        } else {
            (&self.text.rows, self.selected, 0, self.text.rows.len())
        }
    }

    pub(super) fn choose_text_row(&mut self, pane: u64, index: usize) -> Option<&Row> {
        if let Some(list) = &mut self.text.list {
            if list.rows.first()?.pane != pane || !list.select(index) {
                return None;
            }
        } else {
            self.selected = self
                .text
                .rows
                .iter()
                .position(|r| r.pane == pane && r.anchor.index() == index)?;
        }
        self.text_selection()
    }
}

impl TerminalApp {
    pub(in crate::app) fn open_find_list(&mut self, preview: bool, ctx: &ComponentContext<Self>) {
        if self.picker.is_some() {
            return;
        }
        let Some(origin) = self.paste_origin() else {
            return;
        };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.active()
        else {
            return;
        };
        if !tab.find.open || !tab.find_available() || tab.find.query.is_empty() {
            return;
        }
        let query = tab.find.query.clone();
        let options = tab.find.options();
        let (newest_first, selected, page) = tab
            .session
            .frames
            .load()
            .search
            .as_ref()
            .filter(|result| tab.find.matches(result))
            .map_or((false, None, None), |result| {
                let newest = result.page.map_or(result.newest_window, |p| p.newest_first);
                let selected = result.selected.map(|index| {
                    if newest {
                        result.total - 1 - index
                    } else {
                        index
                    }
                });
                (newest, selected, result.page)
            });
        if preview && (tab.find.pending || selected.is_none()) {
            return;
        }
        self.start_picker(Mode::Text, ctx);
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        picker.text.scope = Scope::Pane;
        picker.text.pane_origin = Some(origin);
        picker.text.options = options;
        picker.text.newest_first = newest_first;
        self.edit_text_query(query, ctx);
        let state = &mut self.picker.as_mut().unwrap().text;
        state.initial_match = selected;
        state.find_page = page;
        state.context_from = preview.then_some(ContextOrigin::Find);
        state.seeded = true;
    }

    pub(in crate::app) fn toggle_match_list(
        &mut self,
        offered: Option<(u64, usize)>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self
            .picker
            .as_mut()
            .filter(|p| p.mode == Mode::Text && !p.text.revealing)
        else {
            return;
        };
        if picker.text.list.is_some() {
            picker.text.context_from = None;
            self.cancel_picker(ctx);
            return;
        }
        let Some(row) = picker.text.rows.get(picker.selected) else {
            return;
        };
        let index = row.anchor.index();
        if row.total < 2
            || picker.text.task.is_some()
            || offered.is_some_and(|hit| hit != (row.pane, index))
        {
            return;
        }
        picker.text.context_from = None;
        picker.text.list = Some(MatchList::default());
        self.preview_text_at(index, ctx);
        self.focus_picker_input(0, ctx);
    }

    pub(in crate::app::pane_picker) fn return_from_match_list(
        &mut self,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        let Some(picker) = self.picker.as_mut().filter(|p| {
            p.mode == Mode::Text
                && p.text.scope != Scope::Pane
                && p.text.list.is_some()
                && !p.text.revealing
        }) else {
            return false;
        };
        picker.text.cancel();
        // A late reply for the old page must not overwrite an overview excerpt.
        picker.text.epoch = NEXT_QUERY.fetch_add(1, Ordering::Relaxed);
        self.announce_text_selection();
        self.focus_picker_input(0, ctx);
        true
    }

    pub(in crate::app) fn move_match_list(
        &mut self,
        shortcut: Shortcut,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        let Some(picker) = self
            .picker
            .as_ref()
            .filter(|p| p.mode == Mode::Text && p.text.list.is_some())
        else {
            return false;
        };
        let Some(row) = picker.text_selection() else {
            return true;
        };
        let index = row.anchor.index();
        let size = Picker::text_page_size(self);
        let (rows, selected, offset, _) = picker.text_page();
        // A resize can change how many rows fit after the page was fetched.
        // Follow the displayed edges, including a partially displayed page.
        let first = selected / size * size;
        let end = offset + (first + size).min(rows.len());
        let crossing = match shortcut {
            Shortcut::PickerMove(delta) if delta < 0 && index == 0 => Some(true),
            Shortcut::PickerMove(delta) if delta > 0 && index + 1 == row.total => Some(false),
            Shortcut::PickerPage(delta) if delta < 0 && offset + first == 0 => Some(true),
            Shortcut::PickerPage(delta) if delta > 0 && end == row.total => Some(false),
            _ => None,
        };
        if let Some(previous) = crossing {
            if row.more_matches(previous) {
                self.preview_text_page(PaneSearchTarget::Beyond { previous }, ctx);
            }
            return true;
        }
        let next = match shortcut {
            Shortcut::PickerMove(delta) => index.saturating_add_signed(delta),
            Shortcut::PickerPage(delta) if delta < 0 && offset + first > 0 => {
                index.saturating_sub(size)
            }
            Shortcut::PickerPage(delta) if delta > 0 && end < row.total => end + selected % size,
            _ => return true,
        };
        self.preview_text_at(next.min(row.total - 1), ctx);
        true
    }
}
