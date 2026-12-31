use super::*;
use std::{cmp::Reverse, num::NonZeroU32};
use w11term::ssh::health::{ProcessBaseline, StorageRates, memory_activity::Metric};

mod copy;
mod departed;
pub(super) mod details;
mod filter;
mod match_watch;
mod quick_filters;
mod resident;
pub(super) mod review;
mod tree;

use filter::ProcessFilter;

pub(super) const TITLE: &str = "Processes";
pub(super) const REFRESH: &str = "Refresh processes";
const PAGE: usize = 20;
const ORDERS: [(Order, &str); 11] = [
    (Order::Cpu, "CPU usage"),
    (Order::Memory, "Resident memory"),
    (Order::Pid, "PID"),
    (Order::Name, "Name"),
    (Order::Storage, "Storage I/O"),
    (Order::MajorFaults, "Major page faults"),
    (Order::Threads, "Threads"),
    (Order::Newest, "Newest first"),
    (Order::Oldest, "Oldest first"),
    (Order::RssChange, "RSS change"),
    (Order::Changes, "Process changes"),
];

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub enum Order {
    #[default]
    Cpu,
    Memory,
    Storage,
    MajorFaults,
    Threads,
    Newest,
    Oldest,
    RssChange,
    Changes,
    Pid,
    Name,
}

pub enum Action {
    Open,
    OpenStorage(flame_graph::Connection),
    OpenMajorFaults(flame_graph::Connection),
    Back(Arc<()>),
    Filter(Arc<()>, String),
    QuickFilter(Arc<()>, String, String),
    WatchMatch(Arc<()>, String, bool),
    AcrossTabs(Arc<()>, bool),
    WatchEarlier(Arc<()>, String, bool),
    CopyTable(Arc<()>, Arc<()>),
    Earlier(Arc<()>, departed::Edit),
    ReviewPage(Arc<()>, Arc<()>, usize, Option<(TabId, u64)>),
    Order(Arc<()>, Order),
    MemoryBaseline(Arc<()>, Option<Arc<Snapshot>>),
    Page(Arc<()>, usize),
    Tree(Arc<()>, bool),
    ExpandBranch(Arc<()>, (u32, u64), bool),
    Capture(Arc<()>, u32, u64, process_tools::Tool),
    Journal(Arc<()>, u32, u64),
    Details(details::Action),
}

#[derive(Clone, Copy, Default)]
struct Metrics {
    order: Order,
    previous: ProcessBaseline,
    identities: bool,
    rss_change: bool,
    storage: bool,
    threads: bool,
    age: bool,
}

impl Metrics {
    fn uses_baseline(self) -> bool {
        self.identities || self.rss_change
    }
}

fn age_text(seconds: u64) -> String {
    match seconds {
        0..60 => format!("Age {seconds}s"),
        60..3600 => format!("Age {}m {}s", seconds / 60, seconds % 60),
        3600..86400 => format!(
            "Age {}h {}m {}s",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        ),
        _ => format!(
            "Age {}d {}h {}m {}s",
            seconds / 86400,
            seconds / 3600 % 24,
            seconds / 60 % 60,
            seconds % 60
        ),
    }
}

pub(super) struct Row {
    pid: u32,
    started: u64,
    parent_pid: Option<u32>,
    state: Option<char>,
    threads: Option<u32>,
    age_seconds: Option<u64>,
    name: String,
    folded: String,
    cpu: Option<u64>,
    resident: u64,
    storage: Option<StorageRates>,
    major_millifaults_per_second: Option<u64>,
}

impl Row {
    pub(super) fn from_reading(
        process: &Process,
        cpu: Option<u64>,
        storage: Option<StorageRates>,
        major_millifaults_per_second: Option<u64>,
    ) -> Self {
        let name = diagnostics::safe_text(&process.name);
        Self {
            pid: process.pid,
            started: process.start_ticks(),
            parent_pid: process.parent_pid,
            state: process.state,
            threads: process.threads,
            age_seconds: process.age_seconds,
            folded: name.to_lowercase(),
            name,
            cpu,
            resident: process.resident_bytes,
            storage,
            major_millifaults_per_second,
        }
    }

    fn storage_activity(&self) -> Option<u128> {
        self.storage
            .map(|rates| u128::from(rates.read) + u128::from(rates.write))
    }

    fn view(
        &self,
        visit: &Arc<()>,
        app: &TerminalApp,
        position: Option<tree::Position>,
        can_toggle: bool,
        metrics: Metrics,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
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
        let pid = self.pid;
        let started = self.started;
        let metrics_row = i32::from(position.is_some());
        let detail_visit = visit.clone();
        let identity = format!("PID {pid}");
        let subtitle = match self.state {
            None => caption(&identity).into(),
            Some(code) => {
                let state = format!("{code} · {}", state_label(code));
                Grid::new()
                    .columns([GridLength::Auto, GridLength::Star(1.0)])
                    .column_spacing(6.0)
                    .children((
                        caption(&identity),
                        caption(&state)
                            .grid_column(1)
                            .text_wrapping(TextWrapping::NoWrap)
                            .text_trimming(TextTrimming::CharacterEllipsis)
                            .tooltip_with(title_tools::below(format!(
                                "Process state for {identity} · {state}"
                            ))),
                    ))
            }
        };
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
            .content(detail_with_caption(name, subtitle));
        let capture = View::component::<CaptureMenu>(CaptureInput {
            visit: visit.clone(),
            pid,
            started,
            can_profile: app.flame_graph.pending.is_none(),
            metrics_row,
            sender: ctx.sender(),
        });
        let journal_visit = visit.clone();
        let label = format!("Service journal for PID {pid}");
        let journal =
            title_tools::button(&label)
                .width(32.0)
                .height(32.0)
                .grid_column(4)
                .grid_row(metrics_row)
                .vertical_alignment(VerticalAlignment::Center)
                .on_click(ctx.callback(move |_| {
                    message(Action::Journal(journal_visit.clone(), pid, started))
                }))
                .content(
                    FontIcon::new()
                        .glyph("\u{e8a5}")
                        .tooltip_with(title_tools::below(label)),
                );
        let mut grid = table(app.health.process_grid(
            visit,
            process_tools::Row::Process(pid, started),
            ctx,
        ));
        let name = if let Some(position) = position {
            let branch =
                position
                    .expanded
                    .filter(|_| can_toggle)
                    .map_or_else(View::empty, |expanded| {
                        let verb = if expanded { "Collapse" } else { "Expand" };
                        let label = format!("{verb} children of PID {pid}");
                        let visit = visit.clone();
                        title_tools::button(&label)
                            .width(24.0)
                            .height(28.0)
                            .vertical_alignment(VerticalAlignment::Center)
                            .on_click(ctx.callback(move |_| {
                                message(Action::ExpandBranch(
                                    visit.clone(),
                                    (pid, started),
                                    !expanded,
                                ))
                            }))
                            .content(FontIcon::new().glyph(if expanded {
                                "\u{e70d}"
                            } else {
                                "\u{e76c}"
                            }))
                    });
            Grid::new()
                .grid_column_span(5)
                .margin(Thickness::new(
                    position.depth.min(4) as f64 * 10.0,
                    0.0,
                    0.0,
                    0.0,
                ))
                .columns([GridLength::Pixel(24.0), GridLength::Star(1.0)])
                .children((branch, Border::new().grid_column(1).content(process)))
        } else {
            process
        };
        let parent = if let Some(parent) = self
            .parent_pid
            .filter(|&parent| position.is_some() && parent != 0)
        {
            caption(&format!("Parent PID {parent}"))
                .grid_row(metrics_row)
                .vertical_alignment(VerticalAlignment::Center)
                .into()
        } else {
            View::empty()
        };
        let mut extra = match metrics.order {
            Order::MajorFaults => Some((
                Metric::MajorFaults.label(),
                self.major_millifaults_per_second.map_or_else(
                    || "Major page fault rate unavailable".into(),
                    |rate| Metric::MajorFaults.format(rate),
                ),
            )),
            _ => None,
        };
        let mut append = |label: &'static str, value: String| {
            if let Some((_, text)) = &mut extra {
                text.push_str(" · ");
                text.push_str(&value);
            } else {
                extra = Some((label, value));
            }
        };
        if metrics.storage {
            append(
                "Storage I/O",
                self.storage.map_or_else(
                    || "Storage I/O unavailable".into(),
                    |rates| {
                        format!(
                            "Read {}/s · Write {}/s",
                            bytes(rates.read),
                            bytes(rates.write)
                        )
                    },
                ),
            );
        }
        if metrics.identities {
            append(
                "Process change",
                resident::identity(metrics.previous).into(),
            );
        }
        if metrics.rss_change {
            append(
                "RSS change",
                resident::label(metrics.previous.resident_bytes(), self.resident),
            );
        }
        if metrics.age {
            append(
                "Age",
                self.age_seconds
                    .map_or_else(|| "Age unavailable".into(), age_text),
            );
        }
        if metrics.threads {
            append(
                "Threads",
                match self.threads {
                    None => "Thread count unavailable".into(),
                    Some(1) => "1 thread".into(),
                    Some(n) => format!("{n} threads"),
                },
            );
        }
        let row_count = 1 + usize::from(position.is_some()) + usize::from(extra.is_some());
        if row_count > 1 {
            grid = grid.rows(std::iter::repeat_n(GridLength::Auto, row_count));
        }
        let extra = extra.map_or_else(View::empty, |(label, text)| {
            caption(&text)
                .automation_name(format!("{label} for PID {pid} · {text}"))
                .grid_row(metrics_row + 1)
                .grid_column_span(5)
                .into()
        });
        grid.children((
            name,
            parent,
            caption(&cpu)
                .automation_name(cpu_label)
                .grid_column(1)
                .grid_row(metrics_row)
                .vertical_alignment(VerticalAlignment::Center)
                .horizontal_alignment(HorizontalAlignment::Right),
            caption(&rss)
                .automation_name(format!("Resident memory for PID {} · {rss}", self.pid))
                .grid_column(2)
                .grid_row(metrics_row)
                .vertical_alignment(VerticalAlignment::Center)
                .horizontal_alignment(HorizontalAlignment::Right),
            capture,
            journal,
            extra,
        ))
    }
}

// Rebuilding a flyout during a Health poll invalidates an in-flight
// selection. Keep it mounted while its process and actions are unchanged.
struct CaptureMenu;

#[derive(Clone)]
struct CaptureInput {
    visit: Arc<()>,
    pid: u32,
    started: u64,
    can_profile: bool,
    metrics_row: i32,
    sender: LocalSender<Message>,
}

impl PartialEq for CaptureInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.pid == other.pid
            && self.started == other.started
            && self.can_profile == other.can_profile
            && self.metrics_row == other.metrics_row
    }
}

impl Component for CaptureMenu {
    type Input = CaptureInput;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Self::Input, _: &mut ViewContext<Self>) -> View {
        const PROFILE: &str = "CPU profile…";
        const TRACE: &str = "Syscall trace…";
        let visit = input.visit.clone();
        let (pid, started, can_profile) = (input.pid, input.started, input.can_profile);
        let label = format!("Capture for PID {pid}");
        title_tools::button(&label)
            .width(32.0)
            .height(32.0)
            .grid_column(3)
            .grid_row(input.metrics_row)
            .vertical_alignment(VerticalAlignment::Center)
            .content(
                FontIcon::new()
                    .glyph("\u{e9d2}")
                    .tooltip_with(title_tools::below(label)),
            )
            .menu(Menu::new(
                [
                    command_menu_item("profile", PROFILE, can_profile),
                    MenuItem::item("trace", TRACE),
                ],
                input.sender.callback(move |choice: String| {
                    let tool = match choice.as_str() {
                        PROFILE if can_profile => process_tools::Tool::Profile,
                        TRACE => process_tools::Tool::Trace,
                        _ => return Message::ControlIdle,
                    };
                    message(Action::Capture(visit.clone(), pid, started, tool))
                }),
            ))
    }
}

#[derive(Clone, Copy)]
pub(super) struct StorageCoverage {
    pub(super) readable: usize,
    pub(super) elapsed: Option<Duration>,
}

const STATES: &[(char, &str)] = &[
    ('R', "Running"),
    ('S', "Sleeping"),
    ('D', "Blocked"),
    ('Z', "Zombie"),
    ('T', "Stopped"),
    ('t', "Tracing"),
    ('I', "Idle"),
    ('X', "Dead"),
    ('P', "Parked"),
    ('W', "Waking"),
    ('K', "Wakekill"),
];

fn state_label(code: char) -> &'static str {
    STATES
        .iter()
        .find(|&&(key, _)| key == code)
        .map_or("Unknown", |&(_, label)| label)
}

fn state_code(value: &str) -> Option<char> {
    match value.as_bytes() {
        // Linux distinguishes T (stopped) from t (tracing stop).
        [code] if code.is_ascii_alphabetic() => Some(char::from(*code)),
        _ => STATES
            .iter()
            .find(|(_, label)| label.eq_ignore_ascii_case(value))
            .map(|&(code, _)| code),
    }
}

// Only list controls carry over. PIDs, samples, and inspection targets
// must come from the current browser.
#[derive(Default)]
pub(super) struct Preferences {
    query: String,
    order: Order,
    tree: bool,
    page: usize,
}

impl Preferences {
    pub(super) fn ranked(order: Order) -> Self {
        Self {
            order,
            ..Self::default()
        }
    }

    pub(super) fn open(&self, reading: Option<&Reading>) -> Browser {
        let mut browser = Browser {
            query: self.query.clone(),
            order: self.order,
            page: self.page,
            ..Browser::default()
        };
        browser.tree.enabled = self.tree;
        browser.replace(reading);
        browser
    }
}

#[derive(Default)]
pub(super) struct Browser {
    pub(super) visit: Arc<()>,
    revision: Arc<()>,
    review: std::sync::Weak<review::ReviewedProcesses>,
    copy_note: Option<String>,
    rows: Arc<[Row]>,
    partial: bool,
    status: Option<&'static str>,
    query: String,
    filter_note: Option<String>,
    watch: match_watch::Watch,
    across_tabs: bool,
    metrics: Metrics,
    memory: resident::Memory,
    order: Order,
    matches: Vec<usize>,
    page: usize,
    inspection: Option<details::Inspection>,
    inspection_path: Vec<details::Inspection>,
    inspection_forward: Vec<details::Inspection>,
    ranking_origin: Option<RankedTarget>,
    triage_return: Option<details::TriageReturn>,
    tree: tree::Tree,
    storage: Option<StorageCoverage>,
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

    pub(super) fn edit(&mut self, action: Action, prefs: &mut Preferences) {
        if self.inspection.is_some() {
            return;
        }
        let action = match action {
            Action::QuickFilter(visit, expected, query) if expected == self.query => {
                Action::Filter(visit, query)
            }
            action => action,
        };
        let paging = matches!(&action, Action::Page(..) | Action::ExpandBranch(..));
        // A terminal lookup or resource ranking can temporarily override
        // other controls. Remember only the control the user changed.
        match action {
            Action::Filter(visit, query)
                if Arc::ptr_eq(&visit, &self.visit) && query != self.query =>
            {
                self.filter(query);
                prefs.query.clone_from(&self.query);
            }
            Action::Order(visit, order)
                if Arc::ptr_eq(&visit, &self.visit) && order != self.order =>
            {
                self.order(order);
                prefs.order = order;
            }
            Action::Earlier(visit, edit)
                if self.metrics.identities && Arc::ptr_eq(&visit, &self.visit) =>
            {
                if self.memory.departed.changes_watch(&edit) {
                    self.watch.clear_earlier();
                }
                self.memory.departed.edit(edit);
                return;
            }
            Action::MemoryBaseline(visit, anchor)
                if self.metrics.uses_baseline() && Arc::ptr_eq(&visit, &self.visit) =>
            {
                self.cancel_change_watch();
                self.memory.set_baseline(anchor);
                self.page = 0;
                self.update_matches();
            }
            Action::Tree(visit, enabled)
                if Arc::ptr_eq(&visit, &self.visit) && enabled != self.tree.enabled =>
            {
                self.set_tree(enabled);
                prefs.tree = enabled;
            }
            Action::Page(visit, page) if Arc::ptr_eq(&visit, &self.visit) => self.page(page),
            Action::ExpandBranch(visit, id, expanded) if Arc::ptr_eq(&visit, &self.visit) => {
                self.set_branch(id, expanded);
            }
            _ => return,
        }
        if !paging
            || (self.query == prefs.query
                && self.order == prefs.order
                && self.tree.enabled == prefs.tree)
        {
            prefs.page = self.page;
        }
    }

    pub(super) fn replace(&mut self, reading: Option<&Reading>) {
        // A direct jump to details never displays a sorted process list.
        if self
            .inspection
            .as_ref()
            .is_some_and(|inspection| inspection.from_overview)
        {
            return;
        }
        let was_pinned = self.memory.pinned();
        self.memory.observe(reading);
        if was_pinned && !self.memory.pinned() {
            self.cancel_change_watch();
        }
        self.status = match reading.map(|reading| &reading.snapshot.processes) {
            Some(Processes::Unavailable) => Some("Process readings are unavailable"),
            Some(Processes::Sample(_)) => None,
            _ => Some("Waiting for process readings…"),
        };
        if let Some(rankings) = reading.and_then(|reading| reading.rankings.as_ref()) {
            self.rows = rankings.process_rows.clone();
            self.partial = rankings.cpu_partial;
            self.storage = rankings.storage;
        } else {
            self.rows = Arc::default();
            self.partial = false;
            self.storage = None;
        }
        self.update_matches();
    }

    fn cancel_change_watch(&mut self) {
        self.watch.clear_earlier();
        if ProcessFilter::parse(&self.query)
            .is_ok_and(|filter| filter.includes_rss_change() || filter.includes_identity())
        {
            self.clear_watch();
        }
    }

    pub(super) fn filter(&mut self, query: String) {
        if self.query != query {
            self.clear_watch();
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

    pub(super) fn wants_storage(&self) -> bool {
        self.metrics.storage
    }

    fn storage_coverage(&self) -> String {
        let Some(coverage) = self.storage else {
            return "Waiting for storage I/O samples…".into();
        };
        let processes = self.rows.len();
        let readable = coverage.readable;
        if let Some(elapsed) = coverage.elapsed {
            let comparable = self.rows.iter().filter(|row| row.storage.is_some()).count();
            format!(
                "{comparable} of {processes} processes measured over {:.2} s · {readable} readable",
                elapsed.as_secs_f64()
            )
        } else {
            format!("Measuring storage I/O… · {readable} of {processes} processes readable")
        }
    }

    pub(super) fn page(&mut self, page: usize) {
        let next = page.min(self.pages() - 1);
        if next != self.page {
            self.unlink_review();
            self.page = next;
        }
    }

    pub(super) fn set_tree(&mut self, enabled: bool) {
        if enabled != self.tree.enabled {
            self.tree.enabled = enabled;
            self.page = 0;
            self.update_matches();
        }
    }

    pub(super) fn set_branch(&mut self, id: (u32, u64), expanded: bool) {
        if !self.tree.enabled || !self.query.trim().is_empty() {
            return;
        }
        if self.tree.visible.iter().any(|position| {
            let row = &self.rows[position.index];
            (row.pid, row.started) == id && position.expanded == Some(!expanded)
        }) {
            self.tree.set_expanded(id, expanded);
            self.update_matches();
            if let Some(page) = self.page_of(id) {
                self.page = page;
            }
        }
    }

    fn page_of(&self, id: (u32, u64)) -> Option<usize> {
        let offset = (0..self.visible_count()).find(|&offset| {
            let row = &self.rows[self.visible_row(offset).0];
            (row.pid, row.started) == id
        })?;
        Some(offset / PAGE)
    }

    fn return_to_row(&mut self, id: (u32, u64)) -> Option<process_tools::ReturnRow> {
        self.page(self.page_of(id)?);
        Some(process_tools::ReturnRow::visit(
            &self.visit,
            process_tools::Row::Process(id.0, id.1),
        ))
    }

    fn visible_row(&self, offset: usize) -> (usize, Option<tree::Position>) {
        let position = self.tree.enabled.then(|| self.tree.visible[offset]);
        let index = position.map_or_else(|| self.matches[offset], |position| position.index);
        (index, position)
    }

    fn visible_count(&self) -> usize {
        if self.tree.enabled {
            self.tree.visible.len()
        } else {
            self.matches.len()
        }
    }

    fn pages(&self) -> usize {
        self.visible_count().div_ceil(PAGE).max(1)
    }

    fn update_matches(&mut self) {
        self.unlink_review();
        self.revision = Arc::new(());
        self.copy_note = None;
        let query = self.query.trim();
        let filter = ProcessFilter::parse(query);
        let keep_pin = self.memory.pinned() && self.metrics.order == self.order;
        self.metrics = Metrics {
            order: self.order,
            previous: ProcessBaseline::Unknown,
            identities: self.order == Order::Changes
                || filter.as_ref().is_ok_and(ProcessFilter::includes_identity)
                || (keep_pin && self.metrics.identities),
            storage: self.order == Order::Storage
                || filter.as_ref().is_ok_and(ProcessFilter::includes_storage),
            // Keep a pin when the user is midway through editing a threshold.
            rss_change: self.order == Order::RssChange
                || filter
                    .as_ref()
                    .is_ok_and(ProcessFilter::includes_rss_change)
                || (keep_pin && self.metrics.rss_change),
            threads: self.order == Order::Threads
                || filter.as_ref().is_ok_and(ProcessFilter::includes_threads),
            age: matches!(self.order, Order::Newest | Order::Oldest)
                || filter.as_ref().is_ok_and(ProcessFilter::includes_age),
        };
        if !self.metrics.identities {
            self.watch.clear_earlier();
        }
        self.memory.measure(&self.rows, self.metrics);
        self.filter_note = match &filter {
            Err(help) => Some((*help).into()),
            Ok(filter) => filter.coverage_note(&self.rows, self.tree.enabled),
        };
        self.matches = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                filter
                    .as_ref()
                    .ok()?
                    .matches(row, self.memory.earlier(index))
                    .then_some(index)
            })
            .collect();
        let mut ordered: Vec<_> = if self.tree.enabled {
            (0..self.rows.len()).collect()
        } else {
            std::mem::take(&mut self.matches)
        };
        ordered.sort_unstable_by(|&a, &b| {
            let left = &self.rows[a];
            let right = &self.rows[b];
            let order = match self.order {
                Order::Cpu => Reverse(left.cpu).cmp(&Reverse(right.cpu)),
                Order::Memory => right.resident.cmp(&left.resident),
                Order::Changes => resident::rank(self.memory.earlier(a))
                    .cmp(&resident::rank(self.memory.earlier(b)))
                    .then_with(|| right.started.cmp(&left.started)),
                Order::RssChange => self
                    .memory
                    .change(b, right)
                    .cmp(&self.memory.change(a, left)),
                Order::Threads => right.threads.cmp(&left.threads),
                // Keep tick precision even when two ages display the same whole second.
                Order::Newest => right.started.cmp(&left.started),
                Order::Oldest => left.started.cmp(&right.started),
                Order::Storage => right.storage_activity().cmp(&left.storage_activity()),
                Order::MajorFaults => right
                    .major_millifaults_per_second
                    .cmp(&left.major_millifaults_per_second),
                Order::Pid => left.pid.cmp(&right.pid),
                Order::Name => left.folded.cmp(&right.folded),
            };
            order.then(left.pid.cmp(&right.pid))
        });
        if self.tree.enabled {
            self.tree
                .rebuild(&self.rows, &ordered, &self.matches, !query.is_empty());
        } else {
            self.matches = ordered;
        }
        // A reopened list can be waiting for its first process sample.
        // Clamp its page once actual rows arrive.
        if self.status.is_none() {
            self.page(self.page);
        }
    }

    pub(super) fn view(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let mut body = Vec::new();
        if app.health.connection.is_none() {
            return body;
        }
        let paused = app.health.sampling.paused();
        let filter = self.visit.clone();
        let order = self.visit.clone();
        let tree_visit = self.visit.clone();
        body.extend([
            KeyedView::new(
                "filter",
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(6.0)
                    .children((
                TextBox::new()
                    .automation_name("Filter processes")
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text("Filter by name, PID or condition")
                    .text(&self.query)
                    .on_text_changed(
                        ctx.callback(move |text| message(Action::Filter(filter.clone(), text))),
                    )
                    .tooltip_with(title_tools::below(
                        "Combine filters like pid:42 threads:>=8, ppid:42 worker, age:<5m, state:blocked, cpu:>=25%, rss:>512MiB or rss-change:>=8MiB. Storage rates include read:>1MiB/s, write:0 and io:>512KiB/s. State codes are case sensitive.",
                    )),
                    self.quick_filters(ctx),
                )),
            ),
            KeyedView::new(
                "order",
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(6.0)
                    .children((
                        ComboBox::new()
                            .automation_name("Process order")
                            .items_source(ORDERS.map(|(_, label)| label))
                            .selected_index(
                                ORDERS.iter().position(|(choice, _)| *choice == self.order),
                            )
                            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                                index
                                    .and_then(|index| ORDERS.get(index))
                                    .map_or(Message::ControlIdle, |&(choice, _)| {
                                        message(Action::Order(order.clone(), choice))
                                    })
                            })),
                        CheckBox::new()
                            .grid_column(1)
                            .automation_name("Process tree")
                            .is_checked(self.tree.enabled)
                            .on_is_checked_changed(ctx.callback(move |enabled| {
                                message(Action::Tree(tree_visit.clone(), enabled))
                            }))
                            .content("Process tree"),
                    )),
            ),
        ]);
        if !paused && let Some(option) = self.background_option(app, ctx) {
            body.push(KeyedView::new("process-watch-background", option));
        }
        if let Some(note) = self.watch.note() {
            body.push(KeyedView::new("match-note", caption(&note)));
        }
        if let Some(status) = self.status {
            let status = if paused {
                "Sampling paused · Refresh to collect processes once or resume live readings."
            } else {
                status
            };
            body.push(KeyedView::new("state", self.count_row(status, app, ctx)));
            return body;
        }
        let visible = self.visible_count();
        let can_toggle = self.query.trim().is_empty();
        let matches = self.matches.len();
        let count = if self.tree.enabled && !can_toggle && visible > matches {
            let context = visible - matches;
            let label = if context == 1 {
                "parent row"
            } else {
                "parent rows"
            };
            format!(
                "{matches} of {} processes · {context} {label}",
                self.rows.len()
            )
        } else {
            format!("{visible} of {} processes", self.rows.len())
        };
        body.push(KeyedView::new("count", self.count_row(&count, app, ctx)));
        if let Some(note) = &self.copy_note {
            body.push(KeyedView::new("copy-note", caption(note)));
        }
        if self.metrics.uses_baseline() {
            body.push(KeyedView::new(
                "rss-baseline",
                self.memory.view(&self.visit, self.metrics.identities, ctx),
            ));
        }
        if self.metrics.identities {
            let watch = if paused {
                None
            } else {
                self.earlier_button(ctx)
            };
            body.extend(self.memory.departed.view(&self.visit, watch, ctx));
        }
        if self.partial {
            body.push(KeyedView::new("partial", caption("Partial process sample")));
        }
        if self.wants_storage() {
            body.push(KeyedView::new(
                "storage-coverage",
                caption(&if paused && self.storage.is_none() {
                    "Sampling paused · Refresh twice to measure storage I/O or resume live readings.".into()
                } else {
                    self.storage_coverage()
                }),
            ));
        }
        if let Some(note) = &self.filter_note {
            body.push(KeyedView::new("filter-note", caption(note)));
        }
        if visible == 0 {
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
            table(Grid::new()).children((
                caption("Process"),
                caption("CPU")
                    .grid_column(1)
                    .horizontal_alignment(HorizontalAlignment::Right),
                caption("Resident")
                    .grid_column(2)
                    .horizontal_alignment(HorizontalAlignment::Right),
            )),
        ));
        let start = self.page * PAGE;
        body.extend((start..(start + PAGE).min(visible)).map(|offset| {
            let (index, position) = self.visible_row(offset);
            let row = &self.rows[index];
            KeyedView::new(
                format!("process-{}-{}", row.pid, row.started),
                row.view(
                    &self.visit,
                    app,
                    position,
                    can_toggle,
                    Metrics {
                        previous: self.memory.earlier(index),
                        ..self.metrics
                    },
                    ctx,
                ),
            )
        }));
        body
    }
}

impl TerminalApp {
    pub(super) fn selected_health_process(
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
            self.open_health_inventory(inventory::Browser::for_process(
                pid,
                started,
                inventory::ProcessDestination::Journal,
                "Back to processes",
            ));
        }
    }
}

fn message(action: Action) -> Message {
    Message::Health(super::Action::Processes(action))
}

fn table(grid: Grid) -> Grid {
    grid.columns([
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

    pub(super) fn row(pid: u32, name: &str, resident: u64, cpu: Option<u64>) -> Row {
        Row {
            pid,
            started: 0,
            parent_pid: None,
            name: name.into(),
            folded: name.to_lowercase(),
            resident,
            cpu,
            storage: None,
            major_millifaults_per_second: None,
            state: None,
            threads: None,
            age_seconds: None,
        }
    }

    #[test]
    fn returning_to_a_process_uses_visible_order_and_ignores_hidden_or_reused_pids() {
        let mut rows = (1..=25)
            .map(|pid| row(pid, "worker", pid as u64, None))
            .collect::<Vec<_>>();
        rows[24].parent_pid = Some(1);
        rows[24].started = 7;
        let mut browser = Browser {
            rows: rows.into(),
            ..Default::default()
        };
        browser.update_matches();
        assert!(browser.return_to_row((25, 7)).is_some());
        assert_eq!(browser.page, 1);
        assert!(browser.return_to_row((1, 9)).is_none());
        assert_eq!(browser.page, 1);
        browser.order(Order::Memory);
        assert_eq!(browser.page_of((25, 7)), Some(0));
        browser.order(Order::Pid);
        browser.set_tree(true);
        assert_eq!(browser.page_of((25, 7)), Some(0));
        browser.set_branch((1, 0), false);
        assert!(browser.return_to_row((25, 7)).is_none());
        browser.filter("pid:25".into());
        assert!(browser.return_to_row((25, 7)).is_some());
        assert!(browser.return_to_row((1, 0)).is_some());
        assert!(browser.return_to_row((2, 0)).is_none());
    }

    #[test]
    fn process_controls_survive_a_connecting_split_but_not_a_new_login() {
        let mut panel = Panel::default();
        let first = Connection {
            pane: 1,
            generation: 3,
        };
        let sibling = Connection { pane: 2, ..first };
        panel.select_live(first, "dev@host:22".into(), 17);
        panel.process_action(Action::Open);
        let visit = panel.processes.as_ref().unwrap().visit.clone();
        panel.process_action(Action::Filter(visit.clone(), "worker".into()));
        panel.process_action(Action::Order(visit.clone(), Order::Storage));
        panel.process_action(Action::Tree(visit.clone(), true));
        assert!(panel.process_scope() == ProcessScope::Storage);
        panel.suspend_live();
        let waiting = panel.processes.as_ref().unwrap();
        assert!(waiting.query.is_empty() && !waiting.tree.enabled);
        panel.process_action(Action::Filter(waiting.visit.clone(), "stale".into()));
        panel.select_live(sibling, "dev@host:22".into(), 17);
        panel.process_action(Action::Filter(visit, "late".into()));
        let restored = panel.processes.as_ref().unwrap();
        assert!(restored.tree.enabled && restored.wants_storage());
        assert_eq!(restored.query, "worker");
        panel.process_action(Action::Back(restored.visit.clone()));
        assert!(panel.processes.is_none());
        panel.process_action(Action::Open);
        assert_eq!(panel.processes.as_ref().unwrap().query, "worker");
        panel.select_live(first, "dev@host:22".into(), 18);
        let fresh = panel.processes.as_ref().unwrap();
        assert!(fresh.order == Order::Cpu && !fresh.tree.enabled && fresh.query.is_empty());
    }

    #[test]
    fn temporary_process_lookups_and_rankings_leave_the_saved_page_alone() {
        let mut prefs = Preferences::default();
        let mut list = Browser {
            rows: (1..=35).map(|pid| row(pid, "worker", 0, None)).collect(),
            ..Browser::default()
        };
        list.edit(
            Action::Filter(list.visit.clone(), "worker".into()),
            &mut prefs,
        );
        list.edit(Action::Page(list.visit.clone(), 1), &mut prefs);
        list.filter("42".into());
        list.edit(Action::Page(list.visit.clone(), 0), &mut prefs);
        let mut ranked = Preferences::ranked(Order::MajorFaults).open(None);
        ranked.edit(Action::Page(ranked.visit.clone(), 0), &mut prefs);
        let mut reopened = prefs.open(None);
        assert_eq!(reopened.query, "worker");
        assert!(reopened.order == Order::Cpu);
        assert_eq!(reopened.page, 1);
        reopened.status = None;
        reopened.rows = [row(1, "worker", 0, None)].into();
        reopened.update_matches();
        assert_eq!(reopened.page, 0);
    }

    #[test]
    fn a_capture_menu_cannot_follow_a_pid_to_a_replacement_process() {
        let pid = NonZeroU32::new(42).unwrap();
        let mut browser = Browser {
            rows: [row(42, "worker", 10, None)].into(),
            ..Browser::default()
        };
        assert!(browser.process(pid, 0).is_some());
        browser.rows = [Row {
            started: 23,
            ..row(42, "worker", 10, None)
        }]
        .into();
        assert!(browser.process(pid, 0).is_none());
        assert!(browser.process(pid, 23).is_some());
        browser.rows = Arc::default();
        assert!(browser.process(pid, 23).is_none());
    }

    #[test]
    fn thread_order_uses_live_counts_then_pid_with_unavailable_counts_last() {
        let mut browser = Browser {
            rows: [
                row(1, "unknown", 0, None),
                Row {
                    threads: Some(1),
                    ..row(2, "single", 0, None)
                },
                Row {
                    threads: Some(24),
                    ..row(6, "worker", 0, None)
                },
                Row {
                    threads: Some(24),
                    ..row(5, "worker", 0, None)
                },
            ]
            .into(),
            ..Browser::default()
        };
        browser.order(Order::Threads);
        assert_eq!(browser.matches, [3, 2, 1, 0]);
        assert!(!browser.wants_storage());
        browser.filter("worker".into());
        assert_eq!(browser.matches, [3, 2]);
    }

    #[test]
    fn storage_terms_select_rates_under_any_sort_and_control_the_probe() {
        let mut panel = Panel {
            processes: Some(Browser {
                rows: [
                    Row {
                        storage: Some(StorageRates {
                            read: 1024,
                            write: 4096,
                        }),
                        ..row(42, "worker", 1, None)
                    },
                    Row {
                        storage: Some(StorageRates { read: 0, write: 0 }),
                        ..row(43, "idle", 0, None)
                    },
                    row(44, "unknown", 1, None),
                    Row {
                        storage: Some(StorageRates {
                            read: u64::MAX,
                            write: 1,
                        }),
                        ..row(45, "large", 0, None)
                    },
                ]
                .into(),
                ..Browser::default()
            }),
            ..Panel::default()
        };
        let list = panel.processes.as_mut().unwrap();
        list.filter("pid:42 read:>=1KiB/s WRITE:<=4KiB/s io:5KiB/s".into());
        assert_eq!(list.matches, [0]);
        assert!(list.order == Order::Cpu);
        assert!(panel.process_scope() == ProcessScope::Storage);
        let list = panel.processes.as_mut().unwrap();
        list.order(Order::MajorFaults);
        assert!(list.wants_storage());
        let table = list.table_text("now").unwrap();
        assert!(table.contains("Read B/s\tWrite B/s\tInterval s\tMajor faults/s"));
        assert!(table.contains("\t1024\t4096\t"));
        list.filter("io:>18446744073709551615".into());
        assert_eq!(list.matches, [3]);
        list.filter("io:0".into());
        assert_eq!(list.matches, [1]);
        list.filter("read:0 write:0".into());
        assert_eq!(list.matches, [1]);
        list.filter("write:>1KB/s".into());
        assert_eq!(list.matches, [0]);
        list.filter("worker".into());
        assert!(panel.process_scope() == ProcessScope::Basic);
    }

    #[test]
    fn incomplete_storage_terms_do_not_start_probes_or_arm_a_watch() {
        let mut list = Browser::default();
        for query in [
            "read:",
            "io:-1",
            "write:3MB/m",
            "read:1MB read:1MB",
            "io:1 IO:1",
            "write:0 WRITE:3",
            "io:18446744073709551615KiB/s",
            "read:1 write:",
        ] {
            list.filter(query.into());
            assert!(list.filter_note.is_some() && !list.can_watch(), "{query}");
            assert!(!list.wants_storage(), "{query}");
        }
        list.order(Order::Storage);
        assert!(list.wants_storage());
    }

    #[test]
    fn storage_order_ranks_activity_then_known_idle_then_unmeasured() {
        let mut rows = [
            row(1, "unreadable", 0, None),
            row(2, "idle", 0, None),
            row(3, "writer", 0, None),
            row(4, "reader", 0, None),
        ];
        rows[1].storage = Some(StorageRates { read: 0, write: 0 });
        rows[2].storage = Some(StorageRates {
            read: 1,
            write: u64::MAX,
        });
        rows[3].storage = Some(StorageRates {
            read: u64::MAX,
            write: u64::MAX,
        });
        let mut browser = Browser {
            rows: rows.into(),
            ..Browser::default()
        };
        browser.order(Order::Storage);
        assert_eq!(browser.matches, [3, 2, 1, 0]);
    }

    #[test]
    fn state_filters_distinguish_tracing_and_stopped_and_ignore_unknown_states() {
        let mut browser = Browser {
            rows: [
                Row {
                    state: Some('T'),
                    ..row(1, "Worker", 40, None)
                },
                Row {
                    state: Some('t'),
                    ..row(2, "Worker", 30, None)
                },
                Row {
                    state: Some('D'),
                    parent_pid: Some(42),
                    ..row(3, "Worker", 0, None)
                },
                Row {
                    state: Some('Z'),
                    ..row(4, "Zombie", 10, None)
                },
                row(5, "Zombie", 0, None),
            ]
            .into(),
            ..Browser::default()
        };
        for (query, expected) in [
            ("state:T", 0),
            ("state:stopped", 0),
            ("state:t", 1),
            ("PPID:42 woRK STATE:Blocked", 2),
            ("state:D", 2),
            ("state:zombie", 3),
        ] {
            browser.filter(query.into());
            assert_eq!(browser.matches, [expected], "{query}");
            assert!(
                browser
                    .filter_note
                    .as_ref()
                    .unwrap()
                    .contains("without a reported state")
            );
        }
        for query in ["state:", "state:bad", "state:Z state:S"] {
            browser.filter(query.into());
            assert!(browser.matches.is_empty());
            assert!(
                browser
                    .filter_note
                    .as_ref()
                    .unwrap()
                    .contains("state:blocked")
            );
        }
    }

    #[test]
    fn parent_filter_matches_direct_children_and_keeps_tree_context_and_collapse() {
        let mut browser = Browser {
            rows: [
                Row {
                    parent_pid: Some(0),
                    ..row(42, "worker", 40, None)
                },
                Row {
                    parent_pid: Some(42),
                    ..row(222, "Worker beta", 30, None)
                },
                Row {
                    parent_pid: Some(222),
                    ..row(124, "Worker beta", 50, None)
                },
                Row {
                    parent_pid: Some(42),
                    ..row(8, "worker gamma", 20, None)
                },
                Row {
                    parent_pid: Some(420),
                    ..row(9, "worker beta", 25, None)
                },
            ]
            .into(),
            ..Browser::default()
        };
        browser.filter("ppid:42".into());
        assert_eq!(browser.matches, [3, 1]);
        browser.order(Order::Memory);
        assert_eq!(browser.matches, [1, 3]);
        browser.filter("beta PPID:42 WORK".into());
        assert_eq!(browser.matches, [1]);
        assert!(browser.filter_note.is_none());
        browser.filter(String::new());
        browser.set_tree(true);
        browser.set_branch((42, 0), false);
        browser.filter("ppid:222".into());
        assert_eq!(browser.matches, [2]);
        assert_eq!(
            browser
                .tree
                .visible
                .iter()
                .map(|p| p.index)
                .collect::<Vec<_>>(),
            [0, 1, 2]
        );
        browser.filter(String::new());
        assert_eq!(browser.tree.visible[0].expanded, Some(false));
        assert_eq!(browser.visible_count(), 2);
    }

    #[test]
    fn parent_filter_reports_missing_data_even_without_matches_and_preserves_zero() {
        let mut browser = Browser {
            rows: [row(1, "unknown", 0, None)].into(),
            ..Browser::default()
        };
        browser.filter("ppid:0".into());
        assert_eq!(browser.visible_count(), 0);
        assert_eq!(
            browser.filter_note.as_deref(),
            Some("Parent PIDs are unavailable in this sample")
        );
        browser.rows = [
            row(1, "unknown", 0, None),
            Row {
                parent_pid: Some(0),
                ..row(2, "root", 0, None)
            },
        ]
        .into();
        browser.update_matches();
        assert_eq!(browser.matches, [1]);
        assert_eq!(
            browser.filter_note.as_deref(),
            Some("Parent PIDs available for 1 of 2 processes")
        );
        browser.filter("ppid:9".into());
        assert!(browser.matches.is_empty() && browser.filter_note.is_some());
        browser.filter("1".into());
        assert_eq!(browser.matches, [0]);
        assert!(browser.filter_note.is_none());
    }

    #[test]
    fn pid_terms_combine_with_thresholds_and_do_not_match_names_or_other_workers() {
        let mut browser = Browser {
            rows: [
                Row {
                    parent_pid: Some(1),
                    ..row(42, "worker 1", 512, Some(250))
                },
                row(142, "worker pid:42", 4096, Some(350)),
            ]
            .into(),
            ..Browser::default()
        };
        browser.filter("worker PID:42 cpu:>=25% ppid:1".into());
        assert_eq!(browser.matches, [0]);
        browser.filter("pid:42 rss:>512".into());
        assert!(browser.matches.is_empty());
        browser.filter("42".into());
        assert_eq!(browser.matches, [0]);
        browser.filter("worker 42".into());
        assert_eq!(browser.matches, [1]);
        for query in [
            "pid:",
            "pid:0",
            "pid:+42",
            "pid:-1",
            "pid:4294967296",
            "pid:42 PID:142",
        ] {
            browser.filter(query.into());
            assert!(
                browser.matches.is_empty() && browser.filter_note.is_some(),
                "{query}"
            );
            assert!(!browser.can_watch());
        }
    }

    #[test]
    fn malformed_parent_terms_never_fall_back_to_matching_names() {
        let mut browser = Browser {
            rows: [Row {
                parent_pid: Some(42),
                ..row(1, "ppid:42", 0, None)
            }]
            .into(),
            ..Browser::default()
        };
        for query in [
            "ppid:",
            "ppid:+42",
            "ppid:-42",
            "ppid:4294967296",
            "ppid:42 ppid:42",
        ] {
            browser.filter(query.into());
            assert!(browser.matches.is_empty());
            assert!(
                browser
                    .filter_note
                    .as_deref()
                    .unwrap()
                    .contains("ppid:42 worker")
            );
        }
    }

    #[test]
    fn process_ages_use_start_ticks_for_order_and_elapsed_seconds_for_filters() {
        let mut browser = Browser {
            rows: [
                Row {
                    started: 5,
                    age_seconds: Some(86400),
                    ..row(4, "old", 1, None)
                },
                Row {
                    started: 12,
                    age_seconds: Some(59),
                    threads: Some(8),
                    ..row(99, "worker", 0, None)
                },
                Row {
                    started: 11,
                    age_seconds: Some(59),
                    ..row(2, "worker", 0, None)
                },
                Row {
                    started: 10,
                    age_seconds: Some(60),
                    ..row(3, "worker", 0, None)
                },
                Row {
                    started: 100,
                    ..row(1, "worker", 0, None)
                },
            ]
            .into(),
            ..Browser::default()
        };
        browser.order(Order::Newest);
        assert_eq!(browser.matches, [4, 1, 2, 3, 0]);
        browser.order(Order::Oldest);
        assert_eq!(browser.matches, [0, 3, 2, 1, 4]);
        browser.filter("worker AGE:<1M".into());
        assert_eq!(browser.matches, [2, 1]);
        assert!(
            browser
                .filter_note
                .as_deref()
                .unwrap()
                .contains("timestamp")
        );
        browser.order(Order::Pid);
        browser.filter("age:59s threads:>=2".into());
        assert_eq!(browser.matches, [1]);
        assert!(browser.metrics.age && browser.metrics.threads);
        for query in ["age:>=1d", "age:24h", "age:>60s"] {
            browser.filter(query.into());
            assert_eq!(browser.matches, [0]);
        }
        for query in [
            "age:",
            "age:1",
            "age:2ms",
            "age:-5m",
            "age:1m age:1m",
            "age:18446744073709551615d",
        ] {
            browser.filter(query.into());
            assert!(browser.matches.is_empty());
            assert!(browser.filter_note.as_deref().unwrap().contains("age:<5m"));
        }
        assert_eq!(age_text(0), "Age 0s");
        assert_eq!(age_text(90061), "Age 1d 1h 1m 1s");
    }

    #[test]
    fn resource_filters_combine_with_identity_and_exclude_unmeasured_values() {
        let mut browser = Browser {
            rows: [
                Row {
                    state: Some('D'),
                    threads: Some(8),
                    ..row(1, "worker", 1 << 30, Some(250))
                },
                Row {
                    state: Some('S'),
                    threads: Some(1),
                    ..row(2, "worker", 1 << 29, Some(0))
                },
                row(3, "unknown", 1 << 20, None),
                Row {
                    threads: Some(4),
                    ..row(4, "worker", 1 << 30, Some(1245))
                },
            ]
            .into(),
            ..Browser::default()
        };
        for (query, expected) in [
            ("worker rss:>=1GiB threads:>=8 cpu:>=25% state:D", vec![0]),
            ("CPU:>25 rss:>=1024MiB", vec![3]),
            ("cpu:124.5%", vec![3]),
            ("cpu:<=0", vec![1]),
            ("rss:<1GB", vec![1, 2]),
            ("threads:1", vec![1]),
            ("threads:<8", vec![3, 1]),
            ("rss:=1048576", vec![2]),
            ("rss:>1GiB", vec![]),
        ] {
            browser.filter(query.into());
            assert_eq!(browser.matches, expected, "{query}");
        }
        browser.filter("cpu:0 threads:1".into());
        assert_eq!(browser.matches, [1]);
        let note = browser.filter_note.as_deref().unwrap();
        assert!(note.contains("two comparable samples"));
        assert!(note.contains("without a thread count"));
        for query in [
            "threads:1.5",
            "threads:4294967296",
            "cpu:>=1.22%",
            "cpu:>=",
            "rss:1Gi",
            "rss:1GiB rss:2GiB",
            "cpu:-1",
            "rss:18446744073709551615TiB",
            "cpu:18446744073709551615",
        ] {
            browser.filter(query.into());
            assert!(browser.matches.is_empty(), "{query}");
            assert!(browser.filter_note.is_some(), "{query}");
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
