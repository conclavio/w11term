//! Rows that belonged to a baseline have no live process actions. In
//! particular, a reissued PID must never be a link to its previous owner.
use super::*;
use w11term::{clipboard, diagnostic_text::approval_text, ssh::health::ProcessSample};

const PAGE_SIZE: usize = 8;
const TITLE: &str = "No longer listed";
fn replaced(current: ProcessBaseline) -> Option<bool> {
    match current {
        ProcessBaseline::Reused => Some(true),
        ProcessBaseline::NewlyListed => Some(false),
        ProcessBaseline::Unknown | ProcessBaseline::Continuing(_) => None,
    }
}

struct Entry {
    pid: u32,
    name: String,
    bytes: u64,
    reused: bool,
}

impl Entry {
    fn status(&self) -> &'static str {
        if self.reused { "PID reused" } else { "Absent" }
    }
}

#[derive(Default)]
pub(super) struct List {
    entries: Option<Vec<Entry>>,
    partial: bool,
    expanded: bool,
    query: String,
    page: usize,
    matches: Vec<usize>,
    note: Option<String>,
    revision: Arc<()>,
}

pub enum Edit {
    Expand(bool),
    Filter(String),
    Page(Arc<()>, usize),
    Copy(Arc<()>),
}

impl List {
    pub(super) fn clear_sample(&mut self) {
        self.entries = None;
        self.matches.clear();
        self.note = None;
        self.revision = Arc::new(());
    }

    pub(super) fn ready(&self) -> bool {
        self.entries.is_some()
    }

    pub(super) fn compare(&mut self, previous: &ProcessSample, current: &ProcessSample) {
        let mut entries: Vec<_> = previous
            .readings(None)
            .iter()
            .filter_map(|(process, _)| {
                // Look up the old identity in the later scan. A partial scan
                // can prove replacement, but cannot prove absence.
                let reused = replaced(current.baseline_for(process.pid, process.start_ticks()))?;
                Some(Entry {
                    pid: process.pid,
                    name: approval_text(&process.name),
                    bytes: process.resident_bytes,
                    reused,
                })
            })
            .collect();
        entries.sort_unstable_by_key(|row| (Reverse(row.bytes), row.pid));
        self.entries = Some(entries);
        self.partial = current.partial;
        self.apply_filter();
    }

    fn apply_filter(&mut self) {
        self.revision = Arc::new(());
        self.note = None;
        let query = self.query.trim().to_lowercase();
        let pid = query.parse::<u32>().ok();
        self.matches = self
            .entries
            .as_deref()
            .unwrap_or_default()
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                let include = match pid {
                    Some(pid) => row.pid == pid,
                    None => query.is_empty() || row.name.to_lowercase().contains(&query),
                };
                include.then_some(i)
            })
            .collect();
        self.page = self.page.min(self.pages() - 1);
    }

    fn pages(&self) -> usize {
        self.matches.len().div_ceil(PAGE_SIZE).max(1)
    }

    pub(super) fn watch_query(&self) -> Option<&str> {
        (self.expanded && self.ready() && !self.query.trim().is_empty())
            .then_some(self.query.as_str())
    }

    pub(super) fn changes_watch(&self, edit: &Edit) -> bool {
        match edit {
            Edit::Expand(false) => true,
            Edit::Filter(query) => self.query != *query,
            _ => false,
        }
    }

    pub(super) fn hold_matches(&mut self) -> Option<usize> {
        self.watch_query()?;
        if self.matches.is_empty() {
            return None;
        }
        self.page = 0;
        Some(self.matches.len())
    }

    pub(super) fn edit(&mut self, edit: Edit) {
        if !self.ready() {
            return;
        }
        match edit {
            Edit::Expand(open) => self.expanded = open,
            Edit::Filter(query) if self.expanded && query != self.query => {
                self.query = query;
                self.page = 0;
                self.apply_filter();
            }
            Edit::Page(stamp, page) if self.expanded && Arc::ptr_eq(&stamp, &self.revision) => {
                self.page = page.min(self.pages() - 1);
            }
            Edit::Copy(stamp) if self.expanded => {
                self.note = Some(match self.table_text(&stamp) {
                    Err(reason) => reason.into(),
                    Ok(text) => match clipboard::write(&text) {
                        Ok(()) if self.matches.len() == 1 => "Copied 1 earlier process".into(),
                        Ok(()) => format!("Copied {} earlier processes", self.matches.len()),
                        Err(reason) => format!("Copy failed · {reason}"),
                    },
                });
            }
            _ => {}
        }
    }

    fn table_text(&self, stamp: &Arc<()>) -> Result<String, &'static str> {
        if !Arc::ptr_eq(stamp, &self.revision) {
            return Err("The comparison changed. Pause sampling and copy again.");
        }
        let rows = self
            .entries
            .as_ref()
            .filter(|_| !self.matches.is_empty())
            .ok_or("No earlier processes to copy")?;
        let mut text = String::from("Earlier PID\tEarlier name\tEarlier RSS bytes\tChange");
        for &i in &self.matches {
            let row = &rows[i];
            text.push_str(&format!(
                "\r\n{}\t{}\t{}\t{}",
                row.pid,
                spreadsheet_cell(&row.name),
                row.bytes,
                row.status()
            ));
            if text.len() > clipboard::MAX_TEXT {
                return Err("The table exceeds 1 MiB. Narrow the filter.");
            }
        }
        Ok(text)
    }

    pub(super) fn view(
        &self,
        visit: &Arc<()>,
        watch: Option<View>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        let entries = self.entries.as_ref()?;
        let header = if self.partial {
            format!("{TITLE} · {} confirmed · Partial scan", entries.len())
        } else {
            format!("{TITLE} · {}", entries.len())
        };
        let content = if self.expanded {
            self.rows(entries, visit, watch, ctx)
        } else {
            View::empty()
        };
        let visit = visit.clone();
        Some(KeyedView::new(
            "earlier-processes",
            Expander::new()
                .automation_name(TITLE)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_expanded(self.expanded)
                .on_is_expanded_changed(ctx.callback(move |open| {
                    message(Action::Earlier(visit.clone(), Edit::Expand(open)))
                }))
                .slots([
                    SlotView::new(ExpanderSlot::Header, TextBlock::new().text(header)),
                    SlotView::new(ExpanderSlot::Content, content),
                ]),
        ))
    }

    fn rows(
        &self,
        entries: &[Entry],
        visit: &Arc<()>,
        watch: Option<View>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let filter = visit.clone();
        let copy = visit.clone();
        let revision = self.revision.clone();
        let mut body = vec![
            KeyedView::new(
                "scope",
                caption(if self.partial {
                    "The later scan was partial. Only confirmed PID replacements are shown."
                } else {
                    "Earlier readings across the full baseline. Absence can also mean a change in visibility."
                }),
            ),
            KeyedView::new(
                "search",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .column_spacing(5.)
                    .children((
                        TextBox::new()
                            .automation_name("Filter earlier processes")
                            .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                            .placeholder_text("Earlier name or PID")
                            .text(&self.query)
                            .on_text_changed(ctx.callback(move |query| {
                                message(Action::Earlier(filter.clone(), Edit::Filter(query)))
                            })),
                        watch.unwrap_or_else(View::empty),
                        title_tools::button("Copy earlier processes")
                            .grid_column(2)
                            .width(32.)
                            .height(32.)
                            .is_enabled(!self.matches.is_empty())
                            .on_click(ctx.callback(move |_| {
                                message(Action::Earlier(copy.clone(), Edit::Copy(revision.clone())))
                            }))
                            .content(FontIcon::new().glyph("\u{e8c8}").tooltip_with(
                                title_tools::below("Copy all filtered earlier processes"),
                            )),
                    )),
            ),
        ];
        if let Some(note) = &self.note {
            body.push(KeyedView::new("copy-note", caption(note)));
        }
        if self.matches.is_empty() {
            body.push(KeyedView::new(
                "empty",
                caption("No earlier processes match"),
            ));
        } else {
            let columns = || {
                Grid::new()
                    .columns([GridLength::Pixel(62.), GridLength::STAR, GridLength::Auto])
                    .column_spacing(6.)
            };
            body.push(KeyedView::new(
                "titles",
                columns().children((
                    caption("PID"),
                    caption("Name").grid_column(1),
                    caption("Earlier RSS").grid_column(2),
                )),
            ));
            for &i in self
                .matches
                .iter()
                .skip(self.page * PAGE_SIZE)
                .take(PAGE_SIZE)
            {
                let entry = &entries[i];
                body.push(KeyedView::new(
                    format!("earlier-{}", entry.pid),
                    columns().children((
                        TextBlock::new().text(entry.pid.to_string()),
                        StackPanel::new().grid_column(1).children((
                            TextBlock::new()
                                .text(&entry.name)
                                .automation_name(format!(
                                    "Earlier PID {} · {}",
                                    entry.pid, entry.name
                                ))
                                .text_trimming(TextTrimming::CharacterEllipsis)
                                .tooltip_with(title_tools::below(entry.name.clone())),
                            caption(entry.status()),
                        )),
                        caption(&bytes(entry.bytes))
                            .grid_column(2)
                            .horizontal_alignment(HorizontalAlignment::Right),
                    )),
                ));
            }
        }
        if self.pages() > 1 {
            let nav = |label: &'static str, glyph: &'static str, page: usize| {
                let visit = visit.clone();
                let revision = self.revision.clone();
                title_tools::button(label)
                    .width(32.)
                    .height(28.)
                    .is_enabled(page != self.page && page < self.pages())
                    .on_click(ctx.callback(move |_| {
                        message(Action::Earlier(
                            visit.clone(),
                            Edit::Page(revision.clone(), page),
                        ))
                    }))
                    .content(
                        FontIcon::new()
                            .glyph(glyph)
                            .tooltip_with(title_tools::below(label)),
                    )
            };
            body.push(KeyedView::new(
                "page",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.)
                    .children((
                        nav(
                            "Previous earlier processes",
                            "\u{e76b}",
                            self.page.saturating_sub(1),
                        ),
                        caption(&format!("{} / {}", self.page + 1, self.pages()))
                            .vertical_alignment(VerticalAlignment::Center),
                        nav("Next earlier processes", "\u{e76c}", self.page + 1),
                    )),
            ));
        }
        StackPanel::new().spacing(6.).keyed_children(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unconfirmed_absence_never_receives_a_departure_row() {
        assert_eq!(replaced(ProcessBaseline::Unknown), None);
        assert_eq!(replaced(ProcessBaseline::Continuing(0)), None);
        assert_eq!(replaced(ProcessBaseline::Reused), Some(true));
        assert_eq!(replaced(ProcessBaseline::NewlyListed), Some(false));
    }

    fn watching() -> Browser {
        let mut browser = Browser::default();
        browser.filter("pid:42 change:same".into());
        let list = &mut browser.memory.departed;
        list.entries = Some(Vec::new());
        list.edit(Edit::Expand(true));
        list.edit(Edit::Filter("worker".into()));
        browser.watch_earlier("worker", true);
        browser
    }

    #[test]
    fn missing_watch_needs_a_comparison_and_ignores_the_live_filter() {
        let mut browser = watching();
        assert!(!browser.can_watch());
        browser.watch_match("pid:42 change:same", true);
        assert_eq!(browser.hold_match(), None);
        browser.memory.departed.clear_sample();
        assert_eq!(browser.hold_match(), None);
        let list = &mut browser.memory.departed;
        list.entries = Some(
            (1..=12)
                .map(|pid| Entry {
                    pid,
                    name: "Worker".into(),
                    bytes: 1024,
                    reused: pid == 1,
                })
                .collect(),
        );
        list.apply_filter();
        list.page = 1;
        assert!(browser.matches.is_empty());
        assert_eq!(browser.hold_match(), Some(12));
        assert_eq!(browser.memory.departed.page, 0);
        assert_eq!(browser.hold_match(), None);
        assert_eq!(
            browser.watch.note().as_deref(),
            Some("Paused on 12 earlier processes")
        );
        browser.release_match();
        assert!(browser.watch.note().is_none());
    }

    #[test]
    fn an_earlier_watch_belongs_to_one_filter_and_baseline_only() {
        for edit in [Edit::Expand(false), Edit::Filter("other".into())] {
            let mut browser = watching();
            let visit = browser.visit.clone();
            browser.edit(Action::Earlier(visit, edit), &mut Preferences::default());
            assert!(browser.watch.note().is_none());
            browser.watch_earlier("worker", true);
            assert!(browser.watch.note().is_none());
        }
        let mut browser = watching();
        browser.cancel_change_watch();
        assert!(browser.watch.note().is_none());
        browser.watch_earlier("worker", true);
        browser.watch_earlier("worker", false);
        assert!(browser.watch.note().is_none());
        browser.watch_earlier("worker", true);
        browser.cancel_wait();
        assert!(browser.watch.note().is_none());
    }

    #[test]
    fn filtering_and_copy_cover_the_earlier_rows_but_never_a_later_selection() {
        let mut list = List {
            expanded: true,
            entries: Some(
                (1..=19)
                    .map(|pid| Entry {
                        pid,
                        name: if pid == 1 {
                            "=private".into()
                        } else {
                            "Helper 1".into()
                        },
                        reused: pid == 1,
                        bytes: 1024,
                    })
                    .collect(),
            ),
            ..List::default()
        };
        list.apply_filter();
        let first = list.revision.clone();
        list.edit(Edit::Page(first.clone(), 2));
        assert_eq!(list.page, 2);
        assert_eq!(list.table_text(&first).unwrap().lines().count(), 20);
        list.edit(Edit::Filter("1".into()));
        assert_eq!(list.page, 0);
        assert_eq!(list.matches, [0]);
        assert!(list.table_text(&first).is_err());
        let one = list.table_text(&list.revision).unwrap();
        assert!(one.ends_with("1\t'=private\t1024\tPID reused"));
        list.edit(Edit::Filter("hELpEr".into()));
        assert_eq!(list.matches.len(), 18);
        list.edit(Edit::Page(first, 1));
        assert_eq!(list.page, 0);
        list.clear_sample();
        assert!(!list.ready());
        assert!(list.matches.is_empty());
    }
}
