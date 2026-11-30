use super::*;
use std::{cmp::Reverse, num::NonZeroU32};

pub(super) mod details;

pub(super) const TITLE: &str = "Processes";
pub(super) const REFRESH: &str = "Refresh processes";
const PAGE: usize = 20;
const ORDERS: [(Order, &str); 4] = [
    (Order::Cpu, "CPU usage"),
    (Order::Memory, "Resident memory"),
    (Order::Pid, "PID"),
    (Order::Name, "Name"),
];

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub enum Order {
    #[default]
    Cpu,
    Memory,
    Pid,
    Name,
}

pub enum Action {
    Open,
    Back(Arc<()>),
    Filter(Arc<()>, String),
    Order(Arc<()>, Order),
    Page(Arc<()>, usize),
    Profile(Arc<()>, u32, u64),
    Journal(Arc<()>, u32, u64),
    Details(details::Action),
}

pub(super) struct Row {
    pid: u32,
    started: u64,
    name: String,
    folded: String,
    cpu: Option<u64>,
    resident: u64,
}

impl Row {
    pub(super) fn from_reading(process: &Process, cpu: Option<u64>) -> Self {
        let name = diagnostics::safe_text(&process.name);
        Self {
            pid: process.pid,
            started: process.start_ticks(),
            folded: name.to_lowercase(),
            name,
            cpu,
            resident: process.resident_bytes,
        }
    }

    fn view(&self, visit: &Arc<()>, can_profile: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let cpu = self.cpu.map_or_else(
            || "—".into(),
            |usage| format!("{}.{}%", usage / 10, usage % 10),
        );
        let cpu_label = self.cpu.map_or_else(
            || format!("CPU for PID {} unavailable", self.pid),
            |_| format!("CPU for PID {} · {cpu}", self.pid),
        );
        let rss = bytes(self.resident);
        let name = if self.name.is_empty() {
            "Unnamed process"
        } else {
            &self.name
        };
        let profile_visit = visit.clone();
        let pid = self.pid;
        let started = self.started;
        let detail_visit = visit.clone();
        let process = Button::new()
            .automation_name(format!("Inspect PID {pid}"))
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .padding(Thickness::xy(3.0, 0.0))
            .on_click(ctx.callback(move |_| {
                message(Action::Details(details::Action::Open(
                    detail_visit.clone(),
                    pid,
                    started,
                )))
            }))
            .content(detail(name, &format!("PID {pid}")));
        let label = format!("Profile PID {pid}");
        let profile =
            title_tools::button(&label)
                .width(32.0)
                .height(32.0)
                .grid_column(3)
                .vertical_alignment(VerticalAlignment::Center)
                .is_enabled(can_profile)
                .on_click(ctx.callback(move |_| {
                    message(Action::Profile(profile_visit.clone(), pid, started))
                }))
                .content(
                    FontIcon::new()
                        .glyph("\u{e9d2}")
                        .tooltip_with(title_tools::below(label)),
                );
        let journal_visit = visit.clone();
        let label = format!("Service journal for PID {pid}");
        let journal =
            title_tools::button(&label)
                .width(32.0)
                .height(32.0)
                .grid_column(4)
                .vertical_alignment(VerticalAlignment::Center)
                .on_click(ctx.callback(move |_| {
                    message(Action::Journal(journal_visit.clone(), pid, started))
                }))
                .content(
                    FontIcon::new()
                        .glyph("\u{e8a5}")
                        .tooltip_with(title_tools::below(label)),
                );
        table().children((
            process,
            caption(&cpu)
                .automation_name(cpu_label)
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .horizontal_alignment(HorizontalAlignment::Right),
            caption(&rss)
                .automation_name(format!("Resident memory for PID {} · {rss}", self.pid))
                .grid_column(2)
                .vertical_alignment(VerticalAlignment::Center)
                .horizontal_alignment(HorizontalAlignment::Right),
            profile,
            journal,
        ))
    }
}

#[derive(Default)]
pub(super) struct Browser {
    pub(super) visit: Arc<()>,
    rows: Arc<[Row]>,
    partial: bool,
    status: Option<&'static str>,
    query: String,
    order: Order,
    matches: Vec<usize>,
    page: usize,
    inspection: Option<details::Inspection>,
}

impl Browser {
    fn process(&self, pid: NonZeroU32, started: u64) -> Option<&Row> {
        self.rows
            .iter()
            .find(|row| row.pid == pid.get() && row.started == started)
    }

    pub(super) fn inspection(&self) -> Option<&details::Inspection> {
        self.inspection.as_ref()
    }

    pub(super) fn new(reading: Option<&Reading>) -> Self {
        let mut browser = Self::default();
        browser.replace(reading);
        browser
    }

    pub(super) fn replace(&mut self, reading: Option<&Reading>) {
        self.status = match reading.map(|reading| &reading.snapshot.processes) {
            Some(Processes::Unavailable) => Some("Process readings are unavailable"),
            Some(Processes::Sample(_)) => None,
            _ => Some("Waiting for process readings…"),
        };
        if let Some(rankings) = reading.and_then(|reading| reading.rankings.as_ref()) {
            self.rows = rankings.process_rows.clone();
            self.partial = rankings.cpu_partial;
        } else {
            self.rows = Arc::default();
            self.partial = false;
        }
        self.update_matches();
    }

    pub(super) fn filter(&mut self, query: String) {
        if self.query != query {
            self.query = query;
            self.page = 0;
            self.update_matches();
        }
    }

    pub(super) fn order(&mut self, order: Order) {
        if self.order != order {
            self.order = order;
            self.page = 0;
            self.update_matches();
        }
    }

    pub(super) fn page(&mut self, page: usize) {
        self.page = page.min(self.pages() - 1);
    }

    fn pages(&self) -> usize {
        self.matches.len().div_ceil(PAGE).max(1)
    }

    fn update_matches(&mut self) {
        let query = self.query.trim().to_lowercase();
        let pid = query.parse::<u32>().ok();
        let terms: Vec<_> = query.split_whitespace().collect();
        self.matches = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let matches = pid.map_or_else(
                    || terms.iter().all(|term| row.folded.contains(term)),
                    |pid| row.pid == pid,
                );
                matches.then_some(index)
            })
            .collect();
        self.matches.sort_unstable_by(|&a, &b| {
            let left = &self.rows[a];
            let right = &self.rows[b];
            let order = match self.order {
                Order::Cpu => Reverse(left.cpu).cmp(&Reverse(right.cpu)),
                Order::Memory => right.resident.cmp(&left.resident),
                Order::Pid => left.pid.cmp(&right.pid),
                Order::Name => left.folded.cmp(&right.folded),
            };
            order.then(left.pid.cmp(&right.pid))
        });
        self.page(self.page);
    }

    pub(super) fn view(
        &self,
        eligible: bool,
        can_profile: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let visit = self.visit.clone();
        let mut body = vec![KeyedView::new(
            "back",
            Button::new()
                .style(ButtonStyle::Subtle)
                .on_click(ctx.callback(move |_| message(Action::Back(visit.clone()))))
                .content("Back to Health"),
        )];
        if !eligible {
            return body;
        }
        let filter = self.visit.clone();
        let order = self.visit.clone();
        body.extend([
            KeyedView::new(
                "filter",
                TextBox::new()
                    .automation_name("Filter processes")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by name or exact PID")
                    .text(&self.query)
                    .on_text_changed(
                        ctx.callback(move |text| message(Action::Filter(filter.clone(), text))),
                    ),
            ),
            KeyedView::new(
                "order",
                ComboBox::new()
                    .automation_name("Process order")
                    .items_source(ORDERS.map(|(_, label)| label))
                    .selected_index(ORDERS.iter().position(|(choice, _)| *choice == self.order))
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index
                            .and_then(|index| ORDERS.get(index))
                            .map_or(Message::ControlIdle, |&(choice, _)| {
                                message(Action::Order(order.clone(), choice))
                            })
                    })),
            ),
        ]);
        if let Some(status) = self.status {
            body.push(KeyedView::new("state", caption(status)));
            return body;
        }
        body.push(KeyedView::new(
            "count",
            caption(&format!(
                "{} of {} processes",
                self.matches.len(),
                self.rows.len()
            )),
        ));
        if self.partial {
            body.push(KeyedView::new("partial", caption("Partial process sample")));
        }
        if self.matches.is_empty() {
            return body;
        }
        let pages = self.pages();
        if pages > 1 {
            let navigation = |name: &str, enabled, page| {
                let visit = self.visit.clone();
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .is_enabled(enabled)
                    .on_click(ctx.callback(move |_| message(Action::Page(visit.clone(), page))))
                    .content(name)
            };
            body.push(KeyedView::new(
                "pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(5.0)
                    .children((
                        navigation("Previous page", self.page > 0, self.page.saturating_sub(1)),
                        caption(&format!("{} / {pages}", self.page + 1)),
                        navigation("Next page", self.page + 1 < pages, self.page + 1),
                    )),
            ));
        }
        body.push(KeyedView::new(
            "basis",
            caption("100% CPU is one logical core. Resident memory includes shared pages."),
        ));
        body.push(KeyedView::new(
            "columns",
            table().children((
                caption("Process"),
                caption("CPU")
                    .grid_column(1)
                    .horizontal_alignment(HorizontalAlignment::Right),
                caption("Resident")
                    .grid_column(2)
                    .horizontal_alignment(HorizontalAlignment::Right),
            )),
        ));
        body.extend(
            self.matches
                .iter()
                .skip(self.page * PAGE)
                .take(PAGE)
                .map(|&index| {
                    let row = &self.rows[index];
                    KeyedView::new(
                        format!("process-{}-{}", row.pid, row.started),
                        row.view(&self.visit, can_profile, ctx),
                    )
                }),
        );
        body
    }
}

impl TerminalApp {
    fn selected_health_process(
        &mut self,
        visit: &Arc<()>,
        pid: u32,
        started: u64,
    ) -> Option<(NonZeroU32, Connection, &Row)> {
        let pid = NonZeroU32::new(pid)?;
        let source = self.health.connection?;
        let session = self.triage_session()?;
        if session.pane_id != source.pane
            || session.health_connection_generation() != Some(source.generation)
        {
            return None;
        }
        let row = self.health.process_browser(visit)?.process(pid, started)?;
        Some((pid, source, row))
    }

    pub(super) fn open_process_service_journal(&mut self, visit: &Arc<()>, pid: u32, started: u64) {
        if let Some((pid, _, _)) = self.selected_health_process(visit, pid, started) {
            self.open_health_inventory(inventory::Browser::for_process(pid, started));
        }
    }
}

fn message(action: Action) -> Message {
    Message::Health(super::Action::Processes(action))
}

fn table() -> Grid {
    Grid::new()
        .columns([
            GridLength::Star(1.0),
            GridLength::Pixel(48.0),
            GridLength::Pixel(64.0),
            GridLength::Pixel(32.0),
            GridLength::Pixel(32.0),
        ])
        .column_spacing(6.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pid: u32, name: &str, resident: u64, cpu: Option<u64>) -> Row {
        Row {
            pid,
            started: 0,
            name: name.into(),
            folded: name.to_lowercase(),
            resident,
            cpu,
        }
    }

    #[test]
    fn filter_and_sort_use_the_full_sample_and_preserve_known_zero() {
        let mut browser = Browser {
            rows: [
                row(22, "worker zeta ALPHA", 25, None),
                row(222, "worker beta", 15, Some(0)),
                row(6, "database", 100, Some(2)),
            ]
            .into(),
            ..Browser::default()
        };
        browser.update_matches();
        assert_eq!(browser.matches, [2, 1, 0]);
        browser.order(Order::Memory);
        assert_eq!(browser.matches, [2, 0, 1]);
        browser.order(Order::Name);
        assert_eq!(browser.matches, [2, 1, 0]);
        browser.order(Order::Pid);
        assert_eq!(browser.matches, [2, 0, 1]);
        browser.filter("ALPHA worker".into());
        assert_eq!(browser.matches, [0]);
        browser.filter("22".into());
        assert_eq!(browser.matches, [0]);
        browser.filter("MISSING".into());
        assert!(browser.matches.is_empty());
    }
}
