//! Inspect a fixed set of Find counts without moving the terminal viewport.
use super::*;
use w11term::search::{MAX_QUERY_BYTES, ValueCount};

mod comparison;
mod export;
pub use comparison::CountSnapshot;
use comparison::{Comparison, Table};

pub enum Action {
    Export(export::Export),
    Pin(Arc<()>, Option<Arc<CountSnapshot>>),
    Compare(Arc<()>, Arc<CountSnapshot>),
    Compared(Arc<()>, Option<Arc<Comparison>>),
    Filter(Arc<()>, String),
    Filtered(Arc<()>, Vec<usize>),
    Use(Arc<()>, usize, bool),
}

pub(super) struct Counts {
    origin: clipboard_paste::Origin,
    epoch: u64,
    group: usize,
    rows: Table,
    version: Arc<()>,
    pending: Option<Arc<()>>,
    preparing: Option<Arc<()>>,
    saving: Option<text_export::Subject>,
    pub(super) visible: Vec<usize>,
    filtering: Option<Arc<()>>,
    pub(super) notice: Option<&'static str>,
}

pub(super) fn page_size(app: &TerminalApp) -> usize {
    ((app.window_height - 306.0) / 38.0)
        .floor()
        .clamp(1.0, 16.0) as usize
}

fn filter_values(rows: &Table, query: &str, cancelled: impl Fn() -> bool) -> Vec<usize> {
    let needle = query.to_lowercase();
    (0..rows.len())
        .take_while(|_| !cancelled())
        .filter(|&i| rows.row(i).value.to_lowercase().contains(&needle))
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
        query: String,
        rows: Vec<ValueCount>,
    ) -> Self {
        let label = if group == 0 {
            format!("Pane {} · {query}", origin.pane)
        } else {
            format!("Pane {} · Group {group} · {query}", origin.pane)
        };
        let current = Arc::new(CountSnapshot {
            label,
            total: rows.iter().map(|r| r.count).sum(),
            rows: rows.into(),
        });
        Self {
            version: Arc::new(()),
            pending: None,
            preparing: None,
            saving: None,
            origin,
            epoch,
            group,
            visible: (0..current.rows.len()).collect(),
            rows: Table {
                current,
                comparison: None,
            },
            filtering: None,
            notice: None,
        }
    }

    fn toolbar(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let pinned = app.count_reference.clone();
        let is_pinned = pinned.is_some();
        let can_compare = pinned
            .as_ref()
            .is_some_and(|p| !Arc::ptr_eq(p, &self.rows.current));
        let comparing = self.rows.comparison.is_some();
        let compare_label = if comparing {
            "Show current counts"
        } else {
            "Compare with pinned counts"
        };
        let pin_label = if is_pinned {
            "Clear pinned counts"
        } else {
            "Pin counts as reference"
        };
        let caption = match &pinned {
            Some(snapshot) if comparing => format!(
                "Before · {}   →   Now · {}",
                snapshot.label, self.rows.current.label
            ),
            Some(snapshot) => format!("Pinned · {}", snapshot.label),
            None => self.rows.current.label.clone(),
        };
        let pin = self.version.clone();
        let compare = self.version.clone();
        let reference = pinned.clone();
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .children((
                TextBlock::new()
                    .font_size(12.5)
                    .text(&caption)
                    .vertical_alignment(VerticalAlignment::Center)
                    .text_trimming(TextTrimming::CharacterEllipsis)
                    .tooltip_with(title_tools::below(caption)),
                title_tools::button(pin_label)
                    .grid_column(1)
                    .on_click(ctx.callback(move |_| {
                        Message::FindCounts(Action::Pin(pin.clone(), pinned.clone()))
                    }))
                    .content(FontIcon::new().glyph(if is_pinned { "\u{e77a}" } else { "\u{e718}" }))
                    .tooltip_with(title_tools::below(pin_label)),
                title_tools::button(compare_label)
                    .grid_column(2)
                    .is_enabled(can_compare && self.pending.is_none())
                    .on_click(ctx.callback(move |_| {
                        reference.clone().map_or(Message::ControlIdle, |source| {
                            Message::FindCounts(Action::Compare(compare.clone(), source))
                        })
                    }))
                    .content(FontIcon::new().glyph(if comparing { "\u{e72b}" } else { "\u{e8ab}" }))
                    .tooltip_with(title_tools::below(compare_label)),
            ))
    }

    fn filter(&mut self, query: &str, ctx: &ComponentContext<TerminalApp>) {
        self.version = Arc::new(());
        self.preparing = None;
        self.notice = None;
        self.filtering = None;
        if query.is_empty() {
            self.visible = (0..self.rows.len()).collect();
            return;
        }
        self.visible.clear();
        let ticket = Arc::new(());
        self.filtering = Some(ticket.clone());
        let rows = self.rows.clone();
        let query = query.to_string();
        ctx.spawn_background(move |_| {
            let results = filter_values(&rows, &query, || Arc::strong_count(&ticket) == 1);
            Message::FindCounts(Action::Filtered(ticket, results))
        });
    }

    fn set_comparison(
        &mut self,
        comparison: Option<Arc<Comparison>>,
        query: &str,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        self.pending = None;
        self.rows.comparison = comparison;
        self.filter(query, ctx);
    }

    pub(super) fn view(
        &self,
        picker: &Picker,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let title = if self.rows.comparison.is_some() {
            "Count changes".to_owned()
        } else if self.group == 0 {
            "Match counts".to_owned()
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
        let copy = self.version.clone();
        let filter = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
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
                        self.rows.row(i).value.len() <= w11term::clipboard::MAX_TEXT
                    }))
                    .on_click(ctx.callback(move |_| {
                        current.map_or(Message::ControlIdle, |index| {
                            Message::FindCounts(Action::Use(copy.clone(), index, true))
                        })
                    }))
                    .content(FontIcon::new().glyph("\u{e8c8}"))
                    .tooltip_with(title_tools::below("Copy selected value · Ctrl+Shift+C")),
                self.export_button(app, ctx),
            ));
        let mut lines = Vec::new();
        for pos in first..last {
            let i = self.visible[pos];
            let row = self.rows.row(i);
            let selected = picker.selected == pos;
            let value = preview(row.value);
            let label = if let Some(before) = row.before {
                format!(
                    "{value} · {before} → {} · {:+}",
                    row.count,
                    row.count as i64 - before as i64
                )
            } else {
                format!("{} · {value}", row.count)
            };
            let launch = self.version.clone();
            let row_view = self.rows.columns(Some(&row));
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
        } else if self.pending.is_some() {
            "Comparing…"
        } else if self.filtering.is_some() {
            "Filtering…"
        } else if self.rows.comparison.is_some() && self.rows.len() == 0 {
            "No counts changed"
        } else if current.is_none() {
            "No matching values"
        } else if current.is_some_and(|i| self.rows.row(i).value.len() > MAX_QUERY_BYTES) {
            "Value too long for Find"
        } else {
            "Enter to find the literal value · Esc to go back"
        };
        let summary = if self.rows.comparison.is_some() {
            format!("{} changed values", self.rows.len())
        } else {
            format!("{} total occurrences", self.rows.current.total)
        };
        let status = if last == 0 {
            summary
        } else {
            format!("{}–{last} of {} · {summary}", first + 1, self.visible.len())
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
        let columns = self.rows.columns(None);
        let body = StackPanel::new().spacing(6.0).children((
            header,
            self.toolbar(app, ctx),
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
        query: String,
        rows: Vec<ValueCount>,
        ctx: &ComponentContext<Self>,
    ) {
        self.start_picker(Mode::Counts, ctx);
        if let Some(picker) = &mut self.picker {
            picker.counts = Some(Counts::new(origin, epoch, group, query, rows));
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
            Action::Export(action) => self.count_export(action, ctx),
            Action::Pin(version, expected) => {
                if !Arc::ptr_eq(&version, &counts.version) {
                    return;
                }
                match (&self.count_reference, &expected) {
                    (None, None) => {
                        self.count_reference = Some(counts.rows.current.clone());
                        counts.notice = Some("All counts pinned for this window");
                    }
                    (Some(actual), Some(offered)) if Arc::ptr_eq(actual, offered) => {
                        self.count_reference = None;
                        picker.selected = 0;
                        counts.set_comparison(None, &picker.query, ctx);
                        counts.notice = Some("Pinned counts cleared");
                    }
                    _ => return,
                }
                self.focus_picker_input(0, ctx);
            }
            Action::Compare(version, reference) => {
                if !Arc::ptr_eq(&version, &counts.version)
                    || counts.pending.is_some()
                    || !self
                        .count_reference
                        .as_ref()
                        .is_some_and(|p| Arc::ptr_eq(p, &reference))
                    || Arc::ptr_eq(&counts.rows.current, &reference)
                {
                    return;
                }
                if counts.rows.comparison.is_some() {
                    picker.selected = 0;
                    counts.set_comparison(None, &picker.query, ctx);
                } else {
                    let current = counts.rows.current.clone();
                    let ticket = Arc::new(());
                    counts.pending = Some(ticket.clone());
                    counts.notice = None;
                    ctx.spawn_background(move |_| {
                        let result = Comparison::build(reference, &current, || {
                            Arc::strong_count(&ticket) == 1
                        });
                        Message::FindCounts(Action::Compared(ticket, result.map(Arc::new)))
                    });
                }
                self.focus_picker_input(0, ctx);
            }
            Action::Compared(ticket, comparison) => {
                if counts
                    .pending
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(p, &ticket))
                {
                    picker.selected = 0;
                    counts.set_comparison(comparison, &picker.query, ctx);
                }
            }
            Action::Filter(launch, query) => {
                if !Arc::ptr_eq(&picker.launch, &launch) || picker.query == query {
                    return;
                }
                picker.selected = 0;
                picker.query = query;
                counts.filter(&picker.query, ctx);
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
            if !Arc::ptr_eq(&counts.version, &launch) || !counts.visible.contains(&i) {
                return;
            }
            i
        } else if let Some(&i) = counts.visible.get(picker.selected) {
            i
        } else {
            return;
        };
        let value = counts.rows.row(index).value;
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
        let rows = Table {
            current: Arc::new(CountSnapshot {
                label: String::new(),
                total: 4,
                rows: rows.into(),
            }),
            comparison: None,
        };
        assert_eq!(filter_values(&rows, "a.+", || false), [0, 2]);
        assert_eq!(filter_values(&rows, "á", || false), [3]);
        assert!(filter_values(&rows, "", || true).is_empty());
    }
}
