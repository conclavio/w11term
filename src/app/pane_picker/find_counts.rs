//! Inspect a fixed set of Find counts without moving the terminal viewport.
use super::*;
use w11term::search::{MAX_QUERY_BYTES, ValueCount};

pub enum Action {
    Filter(Arc<()>, String),
    Filtered(Arc<()>, Vec<usize>),
    Use(Arc<()>, usize, bool),
}

pub(super) struct Counts {
    origin: clipboard_paste::Origin,
    epoch: u64,
    group: usize,
    rows: Arc<[ValueCount]>,
    total: usize,
    pub(super) visible: Vec<usize>,
    filtering: Option<Arc<()>>,
    pub(super) notice: Option<&'static str>,
}

pub(super) fn page_size(app: &TerminalApp) -> usize {
    ((app.window_height - 260.0) / 38.0)
        .floor()
        .clamp(1.0, 16.0) as usize
}

fn filter_values(rows: &[ValueCount], query: &str, cancelled: impl Fn() -> bool) -> Vec<usize> {
    let needle = query.to_lowercase();
    rows.iter()
        .enumerate()
        .take_while(|_| !cancelled())
        .filter_map(|(index, row)| row.value.to_lowercase().contains(&needle).then_some(index))
        .collect()
}

fn preview(value: &str) -> String {
    let mut chars = value.chars();
    let mut shown: String = chars.by_ref().take(180).collect();
    if chars.next().is_some() {
        shown.push('…');
    }
    if shown.trim().is_empty() {
        format!("⟨{} spaces⟩", value.chars().count())
    } else {
        shown
    }
}

impl Counts {
    fn new(
        origin: clipboard_paste::Origin,
        epoch: u64,
        group: usize,
        rows: Vec<ValueCount>,
    ) -> Self {
        Self {
            origin,
            epoch,
            group,
            total: rows.iter().map(|row| row.count).sum(),
            visible: (0..rows.len()).collect(),
            rows: rows.into(),
            filtering: None,
            notice: None,
        }
    }

    pub(super) fn view(
        &self,
        picker: &Picker,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let title = if self.group == 0 {
            "Match counts".to_string()
        } else {
            format!("Capture counts · Group {}", self.group)
        };
        let page = page_size(app);
        let first = picker.selected / page * page;
        let last = (first + page).min(self.visible.len());
        let current = self.visible.get(picker.selected).copied();
        let header = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((
                TextBlock::new().font_size(19.0).text(title),
                title_tools::button("Back to Find")
                    .grid_column(1)
                    .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerCancel)))
                    .content(FontIcon::new().glyph("\u{e711}"))
                    .tooltip_with(title_tools::below("Back to Find · Esc")),
            ));
        let launch = picker.launch.clone();
        let copy = picker.launch.clone();
        let filter =
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    TextBox::new()
                        .element_ref(&picker.input)
                        .text(&picker.query)
                        .placeholder_text("Filter values")
                        .automation_name("Filter counted values")
                        .on_text_changed(ctx.callback(move |query| {
                            Message::FindCounts(Action::Filter(launch.clone(), query))
                        })),
                    title_tools::button("Copy counted value")
                        .grid_column(1)
                        .is_enabled(current.is_some_and(|i| {
                            self.rows[i].value.len() <= w11term::clipboard::MAX_TEXT
                        }))
                        .on_click(ctx.callback(move |_| {
                            current.map_or(Message::ControlIdle, |index| {
                                Message::FindCounts(Action::Use(copy.clone(), index, true))
                            })
                        }))
                        .content(FontIcon::new().glyph("\u{e8c8}"))
                        .tooltip_with(title_tools::below("Copy selected value · Ctrl+Shift+C")),
                ));
        let mut lines = Vec::new();
        for pos in first..last {
            let i = self.visible[pos];
            let row = &self.rows[i];
            let selected = picker.selected == pos;
            let value = preview(&row.value);
            let percent = 100.0 * row.count as f64 / self.total as f64;
            let label = format!("{} · {value}", row.count);
            let launch = picker.launch.clone();
            let share = if percent < 0.1 {
                "<0.1%".to_string()
            } else {
                format!("{percent:.1}%")
            };
            let row_view = Grid::new()
                .columns([
                    GridLength::Pixel(76.0),
                    GridLength::STAR,
                    GridLength::Pixel(64.0),
                ])
                .column_spacing(12.0)
                .children((
                    TextBlock::new()
                        .horizontal_alignment(HorizontalAlignment::Right)
                        .text(row.count.to_string()),
                    TextBlock::new()
                        .grid_column(1)
                        .text(&value)
                        .text_trimming(TextTrimming::CharacterEllipsis),
                    TextBlock::new()
                        .grid_column(2)
                        .horizontal_alignment(HorizontalAlignment::Right)
                        .text(share),
                ));
            let button =
                Button::new()
                    .automation_name(&label)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                    .height(36.0)
                    .style(if selected {
                        ButtonStyle::Accent
                    } else {
                        ButtonStyle::Subtle
                    })
                    .on_click(ctx.callback(move |_| {
                        Message::FindCounts(Action::Use(launch.clone(), i, false))
                    }))
                    .content(row_view)
                    .tooltip_with(title_tools::below(label));
            lines.push(KeyedView::new(format!("value-{i}"), button));
        }
        let hint = if let Some(notice) = self.notice {
            notice
        } else if self.filtering.is_some() {
            "Filtering…"
        } else if current.is_none() {
            "No matching values"
        } else if current.is_some_and(|i| self.rows[i].value.len() > MAX_QUERY_BYTES) {
            "Value too long for Find"
        } else {
            "Enter to find the literal value · Esc to go back"
        };
        let status = if last == 0 {
            format!("{} distinct · {} occurrences", self.rows.len(), self.total)
        } else {
            format!(
                "{}–{last} of {} · {} total occurrences",
                first + 1,
                self.visible.len(),
                self.total
            )
        };
        let footer = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .children((
                TextBlock::new()
                    .vertical_alignment(VerticalAlignment::Center)
                    .text(status)
                    .text_trimming(TextTrimming::CharacterEllipsis),
                title_tools::button("Previous counted values")
                    .grid_column(1)
                    .is_enabled(first > 0)
                    .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerPage(-1))))
                    .content(FontIcon::new().glyph("\u{e76b}")),
                title_tools::button("Next counted values")
                    .grid_column(2)
                    .is_enabled(last < self.visible.len())
                    .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerPage(1))))
                    .content(FontIcon::new().glyph("\u{e76c}")),
            ));
        let columns = Grid::new()
            .columns([
                GridLength::Pixel(76.0),
                GridLength::STAR,
                GridLength::Pixel(64.0),
            ])
            .column_spacing(12.0)
            .margin(Thickness::new(12.0, 0.0, 12.0, 0.0))
            .children((
                TextBlock::new()
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .text("Count"),
                TextBlock::new().grid_column(1).text("Value"),
                TextBlock::new()
                    .grid_column(2)
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .text("Share"),
            ));
        let body = StackPanel::new().spacing(6.0).children((
            header,
            filter,
            columns,
            StackPanel::new().spacing(2.0).keyed_children(lines),
            footer,
            TextBlock::new()
                .font_size(12.0)
                .text(hint)
                .text_wrapping(TextWrapping::Wrap),
        ));
        Picker::overlay(
            ScrollViewer::new()
                .max_height((app.window_height - 68.0).max(90.0))
                .content(body),
            (app.width - 32.0).clamp(1.0, 740.0),
        )
    }
}

impl TerminalApp {
    pub(in crate::app) fn open_value_counts(
        &mut self,
        origin: clipboard_paste::Origin,
        epoch: u64,
        group: usize,
        rows: Vec<ValueCount>,
        ctx: &ComponentContext<Self>,
    ) {
        self.start_picker(Mode::Counts, ctx);
        if let Some(picker) = &mut self.picker {
            picker.counts = Some(Counts::new(origin, epoch, group, rows));
            self.restore_picker_focus_after_menu(ctx);
        }
    }

    pub(in crate::app) fn handle_find_counts(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let Some(counts) = &mut picker.counts else {
            return;
        };
        match action {
            Action::Filter(launch, query) => {
                if !Arc::ptr_eq(&picker.launch, &launch) || picker.query == query {
                    return;
                }
                picker.selected = 0;
                picker.query.clone_from(&query);
                counts.notice = None;
                counts.filtering = None;
                if query.is_empty() {
                    counts.visible = (0..counts.rows.len()).collect();
                    return;
                }
                // A saved-size snapshot may hold 32 MiB. Let the window keep
                // handling input and discard old keystrokes before publishing.
                counts.visible.clear();
                let ticket = Arc::new(());
                counts.filtering = Some(ticket.clone());
                let rows = counts.rows.clone();
                ctx.spawn_background(move |_| {
                    let results = filter_values(&rows, &query, || Arc::strong_count(&ticket) == 1);
                    Message::FindCounts(Action::Filtered(ticket, results))
                });
            }
            Action::Filtered(ticket, visible) => {
                if counts
                    .filtering
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, &ticket))
                {
                    counts.filtering = None;
                    counts.visible = visible;
                }
            }
            Action::Use(launch, i, copy) => self.use_count_value(Some((launch, i)), copy, ctx),
        }
    }

    pub(in crate::app) fn use_count_value(
        &mut self,
        clicked: Option<(Arc<()>, usize)>,
        copy: bool,
        ctx: &ComponentContext<Self>,
    ) {
        let origin = self.paste_origin();
        let Some(picker) = &mut self.picker else {
            return;
        };
        let Some(counts) = &mut picker.counts else {
            return;
        };
        if origin != Some(counts.origin) {
            return;
        }
        let index = if let Some((launch, i)) = clicked {
            if !Arc::ptr_eq(&picker.launch, &launch) || !counts.visible.contains(&i) {
                return;
            }
            i
        } else if let Some(&i) = counts.visible.get(picker.selected) {
            i
        } else {
            return;
        };
        let value = &counts.rows[index].value;
        if copy {
            counts.notice = Some(if value.len() > w11term::clipboard::MAX_TEXT {
                "Value exceeds 1 MiB"
            } else if w11term::clipboard::write(value).is_ok() {
                "Value copied"
            } else {
                "Could not copy value"
            });
            self.focus_picker_input(0, ctx);
            return;
        }
        if value.len() > MAX_QUERY_BYTES {
            return;
        }
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        if !tab.find_available() || !tab.find.open || tab.find.epoch != counts.epoch {
            return;
        }
        // Up in Find should restore even a query inherited from another pane.
        tab.find.history.reset(true);
        tab.find.remember(tab.session.frames.load().search.as_ref());
        tab.find.accept_selection(counts.epoch, value.to_string());
        tab.find.sensitive = true;
        tab.find.epoch += 1;
        tab.find.apply(&tab.session);
        self.close_picker(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_value_filter_keeps_rank_and_treats_punctuation_literally() {
        let rows = ["A.+", "ab", "a.+", "Á"].map(|s| ValueCount {
            value: s.into(),
            count: 1,
        });
        assert_eq!(filter_values(&rows, "a.+", || false), [0, 2]);
        assert_eq!(filter_values(&rows, "á", || false), [3]);
        assert!(filter_values(&rows, "", || true).is_empty());
    }
}
