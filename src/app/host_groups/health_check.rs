use super::*;
use crate::app::health::group_comparison as comparison;
use anyhow::{Context, Result};
use chrono::{DateTime, FixedOffset, Local};
use std::sync::Arc;
use w11term::{
    diagnostic_text::bytes,
    ssh::health::{
        self,
        group::{
            self,
            report::{self, RolloutRoster, Sort as Order},
            rollout_setup::{self, NamedPolicy},
        },
    },
};

pub(super) const MENU_LABEL: &str = "Check SSH Health…";
pub(super) const CONTAINERS_LABEL: &str = "Check unhealthy containers…";
pub(super) const FAILED_SERVICES_LABEL: &str = "Check failed services…";
pub(super) const ROLLOUT_CHECK_LABEL: &str = "Check against rollout baseline…";
pub(super) const ROLLOUT_RESTORE_LABEL: &str = "Restore rollout baseline…";
const SAVE_LABEL: &str = "Save Health report…";
const COMPARE_LABEL: &str = "Compare with baseline…";

mod findings;
pub(super) use findings::CheckKind;
mod rollout;
use rollout::Baseline as RolloutBaseline;
mod profiles;
mod repeat;
pub(in crate::app) use profiles::{Plan as RolloutProfilePlan, Row as RolloutProfileRow};

#[derive(Default)]
pub(super) struct State {
    revision: u64,
    check: Option<Check>,
    findings: Option<findings::Page>,
    order: Order,
    rollout_baseline: Option<RolloutBaseline>,
    rollout_restore: Option<Arc<()>>,
    rollout_restore_error: Option<String>,
    queued_watch: Option<repeat::Launch>,
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::app) struct ReviewedRolloutGroup {
    id: TabId,
    revision: u64,
    roster: BTreeMap<u64, String>,
    pub(in crate::app) replacing: bool,
    selection: Option<Box<RolloutSelection>>,
}

#[derive(Clone, PartialEq, Eq)]
struct RolloutSelection {
    before: BTreeSet<u64>,
    cleared_filter: Option<(String, RosterStatus)>,
}

impl ReviewedRolloutGroup {
    pub(in crate::app) fn host_count(&self) -> usize {
        self.roster.len()
    }

    pub(in crate::app) fn selection_caption(&self, purpose: &str) -> Option<String> {
        let change = self.selection.as_ref()?;
        let kept = self
            .roster
            .keys()
            .filter(|pane| change.before.contains(pane))
            .count();
        let count = self.roster.len();
        let noun = if count == 1 { "host" } else { "hosts" };
        let mut changes = vec![format!("Select {count} {purpose} {noun}")];
        let checked = count - kept;
        if checked > 0 {
            changes.push(format!("Check {checked}"));
        }
        let unchecked = change.before.len() - kept;
        if unchecked > 0 {
            changes.push(format!("Uncheck {unchecked}"));
        }
        if change.cleared_filter.is_some() {
            changes.push("Clear roster filters".into());
        }
        Some(format!("{}.", changes.join(" · ")))
    }

    fn apply_selection(&self, group: &mut HostGroup) {
        if let Some(selection) = &self.selection {
            group.selected = self.roster.keys().copied().collect();
            if selection.cleared_filter.is_some() {
                group.filter.clear();
            }
        }
    }
}

const ORDERS: [Order; 7] = [
    Order::Roster,
    Order::Cpu,
    Order::Memory,
    Order::Load,
    Order::RootAvailable,
    Order::RootFreeInodes,
    Order::ShortestUptime,
];

fn order_label(order: Order) -> &'static str {
    match order {
        Order::Roster => "Roster order",
        Order::Cpu => "Highest CPU",
        Order::Memory => "Highest RAM utilization",
        Order::Load => "Highest one-minute load",
        Order::RootAvailable => "Least available space on /",
        Order::RootFreeInodes => "Fewest free inodes on /",
        Order::ShortestUptime => "Shortest uptime",
    }
}

fn memory_percent(reading: &group::Reading) -> Option<f64> {
    (reading.memory_total != 0)
        .then(|| 100.0 * reading.memory_used as f64 / reading.memory_total as f64)
}

struct Check {
    started_at: DateTime<FixedOffset>,
    completed_at: Option<DateTime<FixedOffset>>,
    rows: Vec<Row>,
    running: Option<oneshot::Sender<()>>,
    status: Option<String>,
    baseline_loading: bool,
    comparison: Option<comparison::Page>,
    compare_rollout: Option<rollout::ComparisonInput>,
}

struct Row {
    pane: u64,
    names: filter::Names,
    profile: Option<String>,
    reading: Option<Result<group::Reading, String>>,
}

pub enum Action {
    CheckFindings(CheckKind, BTreeSet<u64>),
    FindingsFinished(u64, Result<findings::Readings, String>),
    FindingsRefresh(u64),
    FindingsCancel(u64),
    FindingsBack(u64),
    InspectFinding(u64, u64, findings::Finding),
    ToggleFindings(u64, u64),
    SelectAffectedHosts(u64, BTreeSet<u64>),
    Open(BTreeSet<u64>),
    Refresh(u64),
    Cancel(u64),
    Back(u64),
    Sort(u64, usize),
    Inspect(u64, u64),
    Save(u64),
    Compare(u64),
    PinRollout(u64),
    RestoreRollout(BTreeSet<u64>),
    RolloutRestored(Arc<()>, Result<Option<Box<RolloutBaseline>>, String>),
    ClearRollout(u64, u64),
    CheckRollout(u64, RolloutOrigin),
    ChooseRolloutPolicy(u64, u64),
    ClearRolloutPolicy(u64, u64),
    RolloutPolicyLoaded(u64, Arc<()>, Result<Option<NamedPolicy>, String>),
    SaveRolloutSetup(u64, u64),
    DismissQueuedWatch,
    BaselineLoaded(u64, Result<Option<Box<comparison::Page>>, String>),
    Finished(u64, Result<group::Results, String>),
}

pub enum RolloutOrigin {
    Report(u64),
    Roster(BTreeSet<u64>),
}

fn message(id: TabId, action: Action) -> Message {
    Message::HostGroup(super::Action::HealthCheck(id, action))
}

fn selected_hosts<'a>(
    page: &HostGroup,
    targets: &'a [Target],
    expected: Option<&BTreeSet<u64>>,
) -> Result<Vec<&'a Target>, &'static str> {
    let selected = page.selected_shown(targets);
    if expected.is_some_and(|expected| *expected != selected) {
        return Err("The checked hosts changed. Choose Check SSH Health again.");
    }
    if selected.is_empty() {
        return Err("Check at least one shown host to collect SSH Health readings.");
    }
    let mut shown: Vec<_> = page
        .shown(targets)
        .filter(|target| selected.contains(&target.pane))
        .collect();
    page.sort_shown(&mut shown);
    Ok(shown)
}

fn rollout_match_error(
    differences: Result<report::RolloutAddressDifferences>,
    matches: &report::RolloutPaneMatches,
) -> anyhow::Error {
    let mut issues = Vec::new();
    let mut describe = |label: &str, addresses: &[String]| {
        if addresses.is_empty() {
            return;
        }
        let shown = addresses
            .iter()
            .take(4)
            .map(|address| w11term::diagnostic_text::safe_text(address))
            .collect::<Vec<_>>()
            .join(", ");
        issues.push(match addresses.len().saturating_sub(4) {
            0 => format!("{label} · {shown}"),
            remaining => format!("{label} · {shown} · {remaining} more"),
        });
    };
    if let Ok(difference) = &differences {
        describe("Missing from checked roster", &difference.missing);
        describe("Extra checked addresses", &difference.extra);
    }
    describe("Unavailable in this SSH group", &matches.unavailable);
    describe("Choose one pane for these addresses", &matches.ambiguous);
    anyhow::anyhow!("{}", issues.join("\n"))
}

impl Check {
    fn idle(&self) -> bool {
        self.running.is_none() && !self.baseline_loading && self.comparison.is_none()
    }

    fn start_error(started_at: DateTime<FixedOffset>, error: &str) -> Self {
        Self {
            status: Some(error.into()),
            ..Self::empty(started_at)
        }
    }

    fn empty(started_at: DateTime<FixedOffset>) -> Self {
        Self {
            started_at,
            completed_at: None,
            rows: Vec::new(),
            running: None,
            status: None,
            baseline_loading: false,
            comparison: None,
            compare_rollout: None,
        }
    }

    fn ordered_rows(&self, order: Order) -> Vec<&Row> {
        let mut rows: Vec<_> = self.rows.iter().collect();
        if matches!(
            order,
            Order::RootAvailable | Order::RootFreeInodes | Order::ShortestUptime
        ) {
            // Preserve exact u64 counts and measured zeroes. Break ties in roster order.
            rows.sort_by_key(|row| {
                let value = row
                    .reading
                    .as_ref()
                    .and_then(|result| result.as_ref().ok())
                    .and_then(|reading| match order {
                        Order::RootFreeInodes => reading.root_inodes.map(|counts| counts.free()),
                        Order::ShortestUptime => Some(reading.uptime_seconds),
                        _ => reading.root_space.map(|space| space.available),
                    });
                (value.is_none(), value)
            });
        } else if order != Order::Roster {
            // Break ties in roster order and keep missing values below measured ones.
            rows.sort_by(
                |left, right| match (right.score(order), left.score(order)) {
                    (Some(right), Some(left)) => right.total_cmp(&left),
                    (right, left) => right.is_some().cmp(&left.is_some()),
                },
            );
        }
        rows
    }

    fn document(&self, group: &str, order: Order) -> Option<report::Report> {
        let completed_at = self.completed_at?;
        let hosts = self
            .ordered_rows(order)
            .into_iter()
            .map(Row::capture)
            .collect::<Option<Vec<_>>>()?;
        Some(report::Report::new(
            group,
            self.started_at,
            completed_at,
            order,
            hosts,
        ))
    }

    fn finish(&mut self, results: Result<group::Results, String>) {
        if self.running.take().is_none() {
            return;
        }
        match results {
            Ok(results) => {
                self.status = None;
                let mut results: BTreeMap<_, _> = results.into_iter().collect();
                for row in &mut self.rows {
                    if let Some(reading) = results.remove(&row.pane) {
                        row.reading = Some(reading);
                    }
                }
                if self.rows.iter().all(|row| row.reading.is_some()) {
                    self.completed_at = Some(Local::now().fixed_offset());
                }
            }
            Err(error) => {
                self.compare_rollout = None;
                self.status = Some(error);
                for row in &mut self.rows {
                    if row.reading.is_none() {
                        row.reading = Some(Err("No reading collected".into()));
                    }
                }
            }
        }
    }

    fn finish_rollout(&mut self, label: &str, order: Order) {
        if let Some(baseline) = self.compare_rollout.take()
            && let Some(current) = self.document(label, order)
        {
            let comparison =
                comparison::Page::live(baseline.report, &current).and_then(|mut page| {
                    if let Some(policy) = baseline.policy {
                        page.apply_policy(policy)?;
                    }
                    Ok(page)
                });
            match comparison {
                Ok(comparison) => self.comparison = Some(comparison),
                Err(error) => {
                    self.status = Some(format!("Could not compare Health reports. {error:#}"))
                }
            }
        }
    }
}

impl Row {
    fn score(&self, order: Order) -> Option<f64> {
        let reading = self.reading.as_ref()?.as_ref().ok()?;
        match order {
            Order::Roster
            | Order::RootAvailable
            | Order::RootFreeInodes
            | Order::ShortestUptime => None,
            Order::Cpu => reading.cpu_percent.map(f64::from),
            Order::Memory => memory_percent(reading),
            Order::Load => Some(reading.load_one_minute),
        }
    }

    fn capture(&self) -> Option<report::Host> {
        let result = self.reading.as_ref()?.as_ref().map_err(String::as_str);
        Some(report::Host::new(
            self.pane,
            &self.names.label,
            self.profile.as_deref(),
            self.names.address(),
            result,
        ))
    }

    fn caption(&self) -> String {
        match &self.reading {
            None => "Waiting for readings…".into(),
            Some(Err(error)) => error.clone(),
            Some(Ok(reading)) => {
                let cpu = reading
                    .cpu_percent
                    .map_or_else(|| "Unavailable".into(), |cpu| format!("{cpu}%"));
                let utilization =
                    memory_percent(reading).map_or_else(String::new, |ram| format!(" ({ram:.1}%)"));
                format!(
                    "CPU {cpu} · RAM {} / {}{utilization} · 1 min load {:.2} · {} · {} · {} · Uptime {}",
                    bytes(reading.memory_used),
                    bytes(reading.memory_total),
                    reading.load_one_minute,
                    group::root_space_caption(reading.root_space),
                    group::root_inodes_caption(reading.root_inodes),
                    reading.sampled_at.format("%H:%M:%S"),
                    group::uptime_duration(reading.uptime_seconds)
                )
            }
        }
    }
}

impl State {
    pub(super) fn is_open(&self) -> bool {
        self.check.is_some() || self.findings.is_some()
    }

    fn install_rollout(&mut self, baseline: RolloutBaseline) {
        self.revision = baseline.revision;
        self.rollout_baseline = Some(baseline);
        self.rollout_restore_error = None;
    }

    pub(super) fn rollout_restore_pending(&self) -> bool {
        self.rollout_restore.is_some()
    }

    pub(super) fn roster_rollout_status(&self) -> View {
        let caption = self.rollout_baseline.as_ref().map(RolloutBaseline::caption);
        let policy = self
            .rollout_baseline
            .as_ref()
            .and_then(RolloutBaseline::policy_caption);
        let restore_status = if self.rollout_restore_pending() {
            Some("Opening rollout baseline…")
        } else {
            self.rollout_restore_error.as_deref()
        };
        if caption.is_none() && restore_status.is_none() {
            return View::empty();
        }
        let status_text = |text: Option<&str>| {
            text.map_or_else(View::empty, |text| {
                TextBlock::new()
                    .text(text)
                    .text_wrapping(TextWrapping::Wrap)
                    .into()
            })
        };
        StackPanel::new().spacing(3.0).children((
            status_text(caption.as_deref()),
            status_text(policy.as_deref()),
            status_text(restore_status),
        ))
    }

    pub(super) fn rollout_check_revision(&self) -> Option<u64> {
        if self.rollout_restore_pending() {
            return None;
        }
        self.rollout_baseline
            .as_ref()
            .filter(|baseline| !baseline.policy_loading())
            .map(|baseline| baseline.revision)
    }

    fn reject_rollout(&mut self, started_at: DateTime<FixedOffset>, error: &str) {
        if let Some(check) = &mut self.check {
            check.status = Some(error.into());
        } else {
            self.revision += 1;
            self.check = Some(Check::start_error(started_at, error));
        }
    }

    pub(super) fn watch_active(&self) -> bool {
        self.watch_waiting()
            || self
                .check
                .as_ref()
                .and_then(|check| check.comparison.as_ref())
                .is_some_and(comparison::Page::watch_active)
    }

    fn install_repeat(
        &mut self,
        archive: comparison::ArchivedWatchRepeat,
        group: String,
        roster: String,
    ) -> u64 {
        self.queued_watch = None;
        self.revision += 1;
        self.check = Some(Check {
            comparison: Some(comparison::Page::repeat_watch(archive, group, roster)),
            ..Check::empty(Local::now().fixed_offset())
        });
        self.revision
    }

    pub(super) fn watch_due(&self, now: std::time::Instant) -> Option<u64> {
        self.check
            .as_ref()?
            .comparison
            .as_ref()?
            .watch_due(now)
            .then_some(self.revision)
    }

    fn comparison_mut(&mut self, revision: u64) -> Option<&mut comparison::Page> {
        if self.revision != revision {
            return None;
        }
        self.check.as_mut()?.comparison.as_mut()
    }

    pub(super) fn view(
        &self,
        id: TabId,
        export_busy: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        if let Some(page) = &self.findings {
            return Some(page.view(id, self.revision, ctx));
        }
        let check = self.check.as_ref()?;
        let revision = self.revision;
        if let Some(comparison) = &check.comparison {
            return Some(comparison.view(
                &comparison::Target::Live(id, revision),
                export_busy,
                ctx,
            ));
        }
        let running = check.running.is_some();
        let summary = check.status.clone().unwrap_or_else(|| {
            if running {
                format!("Checking {} selected hosts…", check.rows.len())
            } else {
                let ready = check
                    .rows
                    .iter()
                    .filter(|row| row.reading.as_ref().is_some_and(Result::is_ok))
                    .count();
                format!("{ready} of {} hosts sampled", check.rows.len())
            }
        });
        let can_use_report =
            check.completed_at.is_some() && !export_busy && !check.baseline_loading;
        let rows = check
            .ordered_rows(self.order)
            .into_iter()
            .map(|row| {
                let pane = row.pane;
                let name = row.names.display(pane);
                KeyedView::new(
                    pane,
                    StackPanel::new().spacing(4.0).children((
                        HyperlinkButton::new()
                            .automation_name(format!("Open SSH Health for {name}"))
                            .on_click(
                                ctx.callback(move |_| message(id, Action::Inspect(revision, pane))),
                            )
                            .content(
                                TextBlock::new()
                                    .text(name)
                                    .text_wrapping(TextWrapping::Wrap),
                            ),
                        TextBlock::new()
                            .text(row.caption())
                            .text_wrapping(TextWrapping::Wrap),
                    )),
                )
            })
            .collect::<Vec<_>>();
        let action: fn(u64) -> Action = if running {
            Action::Cancel
        } else {
            Action::Refresh
        };
        let sort: View = if check.rows.len() > 1 {
            ComboBox::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .automation_name("Sort Health readings")
                .items_source(ORDERS.map(order_label))
                .selected_index(ORDERS.iter().position(|order| *order == self.order))
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        message(id, Action::Sort(revision, index))
                    })
                }))
                .into()
        } else {
            View::empty()
        };
        Some(
            Grid::new()
                .margin(16.0)
                .row_spacing(12.0)
                .rows([GridLength::Auto, GridLength::STAR])
                .children((
                    StackPanel::new().spacing(8.0).children((
                        TextBlock::new().text("SSH group health").font_size(24.0),
                        TextBlock::new()
                            .text(summary)
                            .text_wrapping(TextWrapping::Wrap),
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(8.0)
                            .children((
                                Button::new()
                                    .on_click(
                                        ctx.callback(move |_| message(id, Action::Back(revision))),
                                    )
                                    .content("Back to host group"),
                                Button::new()
                                    .on_click(ctx.callback(move |_| message(id, action(revision))))
                                    .content(if running {
                                        "Cancel health check"
                                    } else {
                                        "Refresh readings"
                                    }),
                                Button::new()
                                    .is_enabled(can_use_report)
                                    .on_click(
                                        ctx.callback(move |_| message(id, Action::Save(revision))),
                                    )
                                    .content(SAVE_LABEL),
                                Button::new()
                                    .is_enabled(can_use_report)
                                    .on_click(
                                        ctx.callback(move |_| {
                                            message(id, Action::Compare(revision))
                                        }),
                                    )
                                    .content(COMPARE_LABEL),
                            )),
                        sort,
                        rollout::toolbar(
                            id,
                            revision,
                            check.idle(),
                            can_use_report,
                            export_busy,
                            self.rollout_baseline.as_ref(),
                            ctx,
                        ),
                    )),
                    ScrollViewer::new()
                        .grid_row(1)
                        .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                        .content(StackPanel::new().spacing(12.0).keyed_children(rows)),
                )),
        )
    }
}

impl TerminalApp {
    pub(in crate::app) fn group_health_watch_retained(&self, id: TabId, watch: u64) -> bool {
        let Some(Page::HostGroup(group)) = self.tabs.get(id).map(|tab| &tab.page) else {
            return false;
        };
        group
            .health_check
            .check
            .as_ref()
            .and_then(|check| check.comparison.as_ref())
            .is_some_and(|page| page.retains_watch_alert(watch))
    }

    pub(in crate::app) fn show_group_health_watch_alert(&mut self, id: TabId, watch: u64) {
        if let Some(page) = self
            .host_group_by_id_mut(id)
            .and_then(|group| group.health_check.check.as_mut())
            .and_then(|check| check.comparison.as_mut())
        {
            page.show_watch_alert(watch);
        }
    }

    pub(super) fn poll_group_health_watches(&mut self, ctx: &ComponentContext<Self>) {
        self.poll_queued_health_watches(ctx);
        let now = std::time::Instant::now();
        let due: Vec<_> = self
            .tabs
            .entries()
            .iter()
            .filter_map(|entry| {
                let Page::HostGroup(page) = &entry.value.page else {
                    return None;
                };
                Some((entry.id, page.health_check.watch_due(now)?))
            })
            .collect();
        for (id, revision) in due {
            let plan = self.control_group_health_plan(id);
            self.collect_group_health_watch_round(id, revision, plan, ctx);
        }
    }

    pub(super) fn handle_host_group_health(
        &mut self,
        id: TabId,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::CheckFindings(kind, expected) => {
                self.check_group_findings(id, kind, expected, ctx)
            }
            Action::SelectAffectedHosts(revision, panes) => {
                self.select_group_findings(id, revision, panes);
            }
            Action::InspectFinding(revision, pane, item) => {
                self.open_group_finding(id, revision, pane, item, ctx);
            }
            Action::ToggleFindings(revision, pane) => {
                if let Some(group) = self.host_group_mut(id)
                    && group.health_check.revision == revision
                    && let Some(page) = &mut group.health_check.findings
                {
                    page.toggle_findings(pane);
                }
            }
            Action::FindingsFinished(revision, result) => {
                if let Some(group) = self.host_group_by_id_mut(id)
                    && group.health_check.revision == revision
                    && let Some(page) = &mut group.health_check.findings
                {
                    page.finish(result);
                }
            }
            Action::FindingsRefresh(revision)
            | Action::FindingsCancel(revision)
            | Action::FindingsBack(revision) => {
                let Some(group) = self
                    .host_group_mut(id)
                    .filter(|group| group.health_check.revision == revision)
                else {
                    return;
                };
                let Some(page) = &mut group.health_check.findings else {
                    return;
                };
                match action {
                    Action::FindingsRefresh(_) if page.idle() => {
                        let expected = page.panes();
                        let kind = page.kind;
                        group.health_check.findings = None;
                        self.check_group_findings(id, kind, expected, ctx);
                    }
                    Action::FindingsCancel(_) => page.finish(Err("Check canceled".into())),
                    Action::FindingsBack(_) => group.health_check.findings = None,
                    _ => {}
                }
            }
            Action::Open(expected) => self.start_host_group_health(id, Some(expected), None, ctx),
            Action::Sort(revision, index) => {
                if let Some(page) = self.host_group_mut(id)
                    && page.health_check.revision == revision
                    && page.health_check.check.is_some()
                    && let Some(&order) = ORDERS.get(index)
                {
                    page.health_check.order = order;
                }
            }
            Action::Inspect(revision, pane) => self.inspect_group_health(id, revision, pane, ctx),
            Action::Save(revision) => self.save_group_health(id, revision, ctx),
            Action::Compare(revision) => self.compare_group_health(id, revision, ctx),
            Action::PinRollout(revision) => self.pin_rollout_baseline(id, revision),
            Action::RestoreRollout(expected) => self.restore_rollout_baseline(id, expected, ctx),
            Action::RolloutRestored(ticket, result) => {
                self.finish_rollout_restore(id, &ticket, result);
            }
            Action::ClearRollout(revision, baseline) => {
                if let Some(page) = self.host_group_mut(id)
                    && page.health_check.revision == revision
                    && page.health_check.check.as_ref().is_some_and(Check::idle)
                    && page.health_check.rollout_check_revision() == Some(baseline)
                {
                    page.health_check.rollout_baseline = None;
                    page.health_check.rollout_restore_error = None;
                }
            }
            Action::CheckRollout(baseline, origin) => {
                self.check_rollout_baseline(id, baseline, origin, ctx)
            }
            Action::ChooseRolloutPolicy(revision, baseline) => {
                self.choose_rollout_policy(id, revision, baseline, ctx)
            }
            Action::SaveRolloutSetup(revision, baseline) => {
                self.save_rollout_setup(id, revision, baseline, ctx)
            }
            Action::DismissQueuedWatch => {
                if let Some(group) = self.host_group_mut(id) {
                    group.health_check.queued_watch = None;
                    self.update_host_group_timer(ctx);
                }
            }
            Action::ClearRolloutPolicy(revision, baseline) => {
                if let Some(baseline) = self.rollout_baseline_from_report(id, revision, baseline) {
                    baseline.clear_policy();
                }
            }
            Action::RolloutPolicyLoaded(revision, ticket, result) => {
                if let Some(page) = self.host_group_by_id_mut(id)
                    && let Some(baseline) = &mut page.health_check.rollout_baseline
                    && baseline.revision == revision
                {
                    baseline.finish_policy(&ticket, result);
                }
            }
            Action::BaselineLoaded(revision, result) => {
                if let Some(page) = self.host_group_by_id_mut(id)
                    && page.health_check.revision == revision
                    && let Some(check) = page.health_check.check.as_mut()
                    && std::mem::take(&mut check.baseline_loading)
                {
                    match result {
                        Ok(comparison) => check.comparison = comparison.map(|value| *value),
                        Err(error) => {
                            check.status =
                                Some(format!("Could not compare Health reports. {error}"));
                        }
                    }
                }
            }
            Action::Finished(revision, result) => {
                let label = self.tabs.get(id).map(|tab| tab.label.clone());
                if let Some(label) = label
                    && let Some(page) = self.host_group_by_id_mut(id)
                    && page.health_check.revision == revision
                    && let Some(check) = page.health_check.check.as_mut()
                {
                    check.finish(result);
                    check.finish_rollout(&label, page.health_check.order);
                }
            }
            Action::Refresh(revision) | Action::Cancel(revision) | Action::Back(revision) => {
                let Some(page) = self
                    .host_group_mut(id)
                    .filter(|page| page.health_check.revision == revision)
                else {
                    return;
                };
                let Some(check) = page.health_check.check.as_mut() else {
                    return;
                };
                match action {
                    Action::Refresh(_) if check.running.is_none() => {
                        self.start_host_group_health(id, None, None, ctx)
                    }
                    Action::Cancel(_) => check.finish(Err("Health check canceled".into())),
                    Action::Back(_) => page.health_check.check = None,
                    _ => {}
                }
            }
        }
    }

    pub(in crate::app) fn live_group_health_comparison_mut(
        &mut self,
        id: TabId,
        revision: u64,
        active: bool,
    ) -> Option<&mut comparison::Page> {
        let page = if active {
            self.host_group_mut(id)
        } else {
            self.host_group_by_id_mut(id)
        }?;
        page.health_check.comparison_mut(revision)
    }

    pub(in crate::app) fn close_live_group_health_comparison(&mut self, id: TabId, revision: u64) {
        if let Some(group) = self.host_group_mut(id)
            && group.health_check.revision == revision
            && let Some(check) = &mut group.health_check.check
        {
            if check
                .comparison
                .as_ref()
                .is_some_and(comparison::Page::watch_only)
            {
                group.health_check.check = None;
            } else {
                check.comparison = None;
            }
        }
    }

    fn save_group_health(&mut self, id: TabId, revision: u64, ctx: &ComponentContext<Self>) {
        if let Some(report) = self.freeze_group_health(id, revision) {
            self.begin_text_export(
                text_export::Subject::SshGroupHealth,
                move |file| report.write(file),
                ctx,
            );
        }
    }

    fn freeze_group_health(&self, id: TabId, revision: u64) -> Option<report::Report> {
        if self.tabs.active_id() != Some(id) || self.export.pending.is_some() {
            return None;
        }
        let Some(AppTab {
            label,
            page: Page::HostGroup(page),
        }) = self.tabs.get(id)
        else {
            return None;
        };
        let state = &page.health_check;
        let check = state.check.as_ref()?;
        if state.revision != revision || check.baseline_loading || check.comparison.is_some() {
            return None;
        }
        check.document(label, state.order)
    }

    fn pin_rollout_baseline(&mut self, id: TabId, revision: u64) {
        let Some(report) = self.freeze_group_health(id, revision) else {
            return;
        };
        let Some(page) = self.host_group_mut(id) else {
            return;
        };
        let state = &mut page.health_check;
        if state
            .rollout_baseline
            .as_ref()
            .is_none_or(|baseline| baseline.revision != revision && !baseline.policy_loading())
            && let Some(check) = &mut state.check
        {
            state.rollout_baseline = Some(RolloutBaseline::capture(revision, report, &check.rows));
            state.rollout_restore_error = None;
            check.status = None;
        }
    }

    fn check_rollout_baseline(
        &mut self,
        id: TabId,
        baseline: u64,
        origin: RolloutOrigin,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(page) = self.host_group_mut(id) else {
            return;
        };
        let state = &page.health_check;
        if state.rollout_check_revision() != Some(baseline) {
            return;
        }
        let selected = match origin {
            RolloutOrigin::Report(revision)
                if state.revision == revision && state.check.as_ref().is_some_and(Check::idle) =>
            {
                None
            }
            RolloutOrigin::Roster(expected) if !state.is_open() => Some(expected),
            _ => return,
        };
        self.start_host_group_health(id, selected, Some(baseline), ctx);
    }

    fn restore_rollout_baseline(
        &mut self,
        id: TabId,
        expected: BTreeSet<u64>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(owner) = self
            .keyboard
            .hwnd()
            .filter(|_| self.export.pending.is_none())
        else {
            return;
        };
        let targets = self.host_group_targets();
        let Some(page) = self.host_group_mut(id) else {
            return;
        };
        if page.health_check.is_open() || page.health_check.rollout_restore_pending() {
            return;
        }
        let roster = match selected_hosts(page, &targets, Some(&expected)) {
            Ok(shown) => shown
                .into_iter()
                .map(|target| (target.pane, target.names.address().to_owned()))
                .collect(),
            Err(_) => {
                page.health_check.rollout_restore_error = Some(
                    "The checked, shown hosts changed. Choose Restore rollout baseline again."
                        .into(),
                );
                return;
            }
        };
        let ticket = Arc::new(());
        let state = &mut page.health_check;
        state.rollout_restore = Some(ticket.clone());
        state.rollout_restore_error = None;
        let revision = state.revision + 1;
        let owner = owner.0 as usize;
        let rejected = message(
            id,
            Action::RolloutRestored(
                ticket.clone(),
                Err("The baseline picker is unavailable".into()),
            ),
        );
        ctx.spawn_background_with_rejection(
            move |scope| {
                let load = || -> Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let Some(selected) = file_picker::pick(
                        owner,
                        file_picker::Purpose::RestoreSshGroupHealthRollout,
                    )?
                    else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let (report, policy) = rollout_setup::load(&selected.path)?;
                    let baseline =
                        RolloutBaseline::restore(revision, Arc::new(report), roster, policy)?;
                    Ok(Some(Box::new(baseline)))
                };
                message(
                    id,
                    Action::RolloutRestored(ticket, load().map_err(|error| format!("{error:#}"))),
                )
            },
            rejected,
        );
    }

    fn finish_rollout_restore(
        &mut self,
        id: TabId,
        ticket: &Arc<()>,
        result: Result<Option<Box<RolloutBaseline>>, String>,
    ) {
        let targets = result
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .map(|_| self.host_group_targets());
        let Some(page) = self.host_group_by_id_mut(id) else {
            return;
        };
        if !page
            .health_check
            .rollout_restore
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, ticket))
        {
            return;
        }
        let result = result.and_then(|baseline| {
            if let Some(baseline) = baseline.as_ref()
                && let Some(targets) = targets.as_ref()
                && !selected_hosts(page, targets, None).is_ok_and(|shown| baseline.matches(&shown))
            {
                return Err(
                    "The checked, shown hosts changed while the baseline was opening.".into(),
                );
            }
            Ok(baseline)
        });
        let state = &mut page.health_check;
        state.rollout_restore = None;
        match result {
            Ok(Some(baseline)) => {
                state.install_rollout(*baseline);
            }
            Ok(None) => {}
            Err(error) => {
                state.rollout_restore_error =
                    Some(format!("Could not restore rollout baseline. {error}"));
            }
        }
    }

    pub(in crate::app) fn saved_rollout_groups(&self) -> Vec<(TabId, String)> {
        self.tabs
            .entries()
            .iter()
            .filter(|entry| matches!(entry.value.page, Page::HostGroup(_)))
            .map(|entry| (entry.id, entry.value.label.clone()))
            .collect()
    }

    pub(in crate::app) fn repeat_group_health_watch(
        &mut self,
        reviewed: &ReviewedRolloutGroup,
        archive: comparison::ArchivedWatchRepeat,
        ctx: &ComponentContext<Self>,
    ) -> Result<()> {
        let changed = "The SSH group or its selection changed. Refresh the watch review.";
        let id = reviewed.id;
        let current = self
            .review_saved_health_roster(id, &archive.plan.roster)
            .context(changed)?;
        anyhow::ensure!(current == *reviewed, "{changed}");
        let Some(AppTab {
            label,
            page: Page::HostGroup(page),
        }) = self.tabs.get(id)
        else {
            anyhow::bail!("{changed}");
        };
        let targets = self.host_group_targets();
        let selected = current.roster.keys().copied().collect();
        let mut hosts: Vec<_> = page
            .scoped_targets(&targets)
            .filter(|target| current.roster.contains_key(&target.pane))
            .collect();
        sort_roster(page.roster_preferences.order, &mut hosts, &selected);
        let roster = group::snapshot_roster_token(
            current
                .roster
                .iter()
                .map(|(pane, address)| (*pane, address.as_str())),
        )?;
        let snapshot = self.group_health_snapshot(label, hosts);
        anyhow::ensure!(snapshot.roster_token()? == roster, "{changed}");
        let group = self.host_group_by_id_mut(id).context(changed)?;
        current.apply_selection(group);
        let revision = group
            .health_check
            .install_repeat(archive, snapshot.label.clone(), roster);
        self.tabs.select(id);
        self.close_health();
        self.sync_selection(ctx);
        self.activate(ctx);
        self.collect_group_health_watch_round(id, revision, Ok(snapshot), ctx);
        self.update_host_group_timer(ctx);
        Ok(())
    }

    pub(in crate::app) fn open_rollout_profile_group(
        &mut self,
        report: Arc<report::Report>,
        policy: NamedPolicy,
        members: Vec<(String, SshOptions)>,
        ctx: &ComponentContext<Self>,
    ) -> Result<()> {
        self.check_saved_group_launch()?;
        let (id, _) = self.install_rollout_group(report, policy, members)?;
        self.tabs.select(id);
        self.close_health();
        self.sync_selection(ctx);
        self.activate(ctx);
        Ok(())
    }

    pub(in crate::app) fn control_open_group_health_profiles(
        &mut self,
        request: w11term::control::SshGroupHealthLaunch,
        ctx: &ComponentContext<Self>,
    ) -> Result<serde_json::Value> {
        use w11term::control::SshGroupHealthLaunchSource::{Rollout, Watch};
        let catalog = self.store.catalog()?;
        let (mut plan, name, policy) = match &request.source {
            Rollout { baseline, policy } => (
                RolloutProfilePlan::new(baseline, &catalog)?,
                baseline.group_name().to_owned(),
                Some(policy.clone()),
            ),
            Watch { name, roster } => (
                RolloutProfilePlan::for_addresses(roster.addresses(), &catalog),
                w11term::diagnostic_text::safe_text(name),
                None,
            ),
        };
        plan.choose_profiles(&request.profiles)?;
        let window_id = self.registry.window_id();
        let mut result = serde_json::json!({ "window_id": window_id, "name": name });
        if let Some(policy) = policy {
            result["policy"] = serde_json::json!(policy);
        }
        if request.dry_run {
            let hosts: Vec<_> = plan
                .rows
                .iter()
                .map(|row| {
                    serde_json::json!({
                        "endpoint": row.address,
                        "profile": row.selected_profile().map(|(name, _)| name),
                        "candidates": row.profiles.iter().map(|(name, _)| name).collect::<Vec<_>>(),
                    })
                })
                .collect();
            result["dry_run"] = serde_json::json!(true);
            result["launchable"] = serde_json::json!(plan.ready());
            result["hosts"] = serde_json::json!(hosts);
            return Ok(result);
        }

        let members = plan
            .members()
            .context("Review matches with --dry-run before launching")?;
        let previous = self.tabs.active_id();
        let (id, launched) = match request.source {
            Rollout { baseline, policy } => {
                self.install_rollout_group(Arc::new(baseline), policy, members)?
            }
            Watch { name, roster } => {
                let group = self.install_watch_group(&name, &roster, members)?;
                result["roster_token"] = serde_json::json!(group::snapshot_roster_token(
                    group
                        .roster
                        .iter()
                        .map(|(pane, address)| (*pane, address.as_str())),
                )?);
                (group.id, group.panes)
            }
        };
        self.tabs.select(previous.unwrap_or(id));
        self.sync_selection(ctx);
        self.publish_panes();
        let members: Vec<_> = launched
            .into_iter()
            .zip(plan.rows)
            .map(|(pane, row)| {
                serde_json::json!({
                    "profile": row.selected_profile().map(|(name, _)| name),
                    "endpoint": row.address,
                    "pane_id": pane.pane_id,
                    "tab_id": pane.tab_id,
                })
            })
            .collect();
        result["tab_id"] = serde_json::json!(id);
        result["members"] = serde_json::json!(members);
        Ok(result)
    }

    fn install_rollout_group(
        &mut self,
        report: Arc<report::Report>,
        policy: NamedPolicy,
        members: Vec<(String, SshOptions)>,
    ) -> Result<(TabId, Vec<LaunchedGroupPane>)> {
        let addresses: Vec<_> = members
            .iter()
            .map(|(_, ssh)| address::display(&ssh.user, &ssh.host, ssh.port))
            .collect();
        let sampled = report.match_rollout_roster(addresses.iter().map(String::as_str))?;
        let name = w11term::diagnostic_text::safe_text(report.group_name());
        let id = self.new_host_group_tab(Some(&name));
        let panes = self.install_host_group_panes(
            id,
            BTreeSet::new(),
            members.into_iter().map(|(name, ssh)| (Some(name), ssh)),
            PaneLaunch::Select,
            None,
        );
        let roster = panes
            .iter()
            .zip(addresses)
            .map(|(pane, address)| (pane.pane_id, address))
            .collect();
        self.host_group_by_id_mut(id)
            .expect("the new rollout has its own SSH group tab")
            .health_check
            .install_rollout(RolloutBaseline::new(
                1,
                report,
                roster,
                sampled,
                Some(policy),
            ));
        Ok((id, panes))
    }

    pub(in crate::app) fn review_rollout_group(
        &self,
        id: TabId,
        report: &report::Report,
    ) -> Result<ReviewedRolloutGroup> {
        self.review_saved_health_roster(id, &report.rollout_roster()?)
    }

    pub(in crate::app) fn review_saved_health_roster(
        &self,
        id: TabId,
        required: &RolloutRoster,
    ) -> Result<ReviewedRolloutGroup> {
        let Some(Page::HostGroup(page)) = self.tabs.get(id).map(|tab| &tab.page) else {
            anyhow::bail!("This SSH group is no longer open.");
        };
        let state = &page.health_check;
        anyhow::ensure!(
            !state.is_open() && !state.rollout_restore_pending(),
            "Return to this group's roster and let any pending restore finish before using saved Health data."
        );
        anyhow::ensure!(
            !state.watch_waiting(),
            "Cancel this group's queued Health watch before using other saved Health data."
        );
        let targets = self.host_group_targets();
        let shown = page
            .shown(&targets)
            .map(|target| target.pane)
            .collect::<BTreeSet<_>>();
        let roster: BTreeMap<_, _> = page
            .scoped_targets(&targets)
            .filter(|target| shown.contains(&target.pane) && page.selected.contains(&target.pane))
            .map(|target| (target.pane, target.names.address().to_owned()))
            .collect();
        let mut scope = ReviewedRolloutGroup {
            id,
            revision: state.revision,
            roster,
            replacing: state.rollout_baseline.is_some(),
            selection: None,
        };

        let differences = required.address_differences(scope.roster.values().map(String::as_str));
        if differences
            .as_ref()
            .is_ok_and(|difference| difference.missing.is_empty() && difference.extra.is_empty())
        {
            return Ok(scope);
        }

        let matched = required.pane_matches(
            page.scoped_targets(&targets)
                .map(|target| (target.pane, target.names.address())),
        );
        if !matched.unavailable.is_empty() || !matched.ambiguous.is_empty() {
            return Err(rollout_match_error(differences, &matched));
        }
        let cleared_filter = matched
            .panes
            .keys()
            .any(|pane| !shown.contains(pane))
            .then(|| (page.filter.query().to_owned(), page.filter.status()));
        scope.roster = matched.panes;
        scope.selection = Some(Box::new(RolloutSelection {
            before: page.selected.clone(),
            cleared_filter,
        }));
        Ok(scope)
    }

    pub(in crate::app) fn apply_reviewed_rollout(
        &mut self,
        reviewed: &ReviewedRolloutGroup,
        report: Arc<report::Report>,
        policy: NamedPolicy,
        ctx: &ComponentContext<Self>,
    ) -> Result<()> {
        let changed = "The checked roster or retained baseline changed. Review the group again.";
        let current = self
            .review_rollout_group(reviewed.id, &report)
            .context(changed)?;
        anyhow::ensure!(current == *reviewed, "{changed}");
        let baseline = RolloutBaseline::restore(
            current.revision + 1,
            report,
            current.roster.clone(),
            Some(policy),
        )?;
        let group = self
            .host_group_by_id_mut(reviewed.id)
            .context("This SSH group is no longer open.")?;
        current.apply_selection(group);
        group.health_check.install_rollout(baseline);
        self.tabs.select(reviewed.id);
        self.close_health();
        self.sync_selection(ctx);
        self.activate(ctx);
        Ok(())
    }

    fn rollout_baseline_from_report(
        &mut self,
        id: TabId,
        revision: u64,
        baseline: u64,
    ) -> Option<&mut RolloutBaseline> {
        let state = &mut self.host_group_mut(id)?.health_check;
        if state.revision != revision || !state.check.as_ref().is_some_and(Check::idle) {
            return None;
        }
        state
            .rollout_baseline
            .as_mut()
            .filter(|candidate| candidate.revision == baseline)
    }

    fn choose_rollout_policy(
        &mut self,
        id: TabId,
        revision: u64,
        baseline: u64,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(owner) = self
            .keyboard
            .hwnd()
            .filter(|_| self.export.pending.is_none())
        else {
            return;
        };
        let Some(ticket) = self
            .rollout_baseline_from_report(id, revision, baseline)
            .and_then(RolloutBaseline::begin_policy)
        else {
            return;
        };
        let owner = owner.0 as usize;
        let rejected = message(
            id,
            Action::RolloutPolicyLoaded(
                baseline,
                ticket.clone(),
                Err("The policy picker is unavailable".into()),
            ),
        );
        ctx.spawn_background_with_rejection(
            move |scope| {
                let load = || -> Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let Some(selected) =
                        file_picker::pick(owner, file_picker::Purpose::OpenSshGroupHealthPolicy)?
                    else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    Ok(Some(NamedPolicy::load(&selected.path)?))
                };
                message(
                    id,
                    Action::RolloutPolicyLoaded(
                        baseline,
                        ticket,
                        load().map_err(|error| format!("{error:#}")),
                    ),
                )
            },
            rejected,
        );
    }

    fn save_rollout_setup(
        &mut self,
        id: TabId,
        revision: u64,
        baseline: u64,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(rollout::ComparisonInput {
            report,
            policy: Some(policy),
        }) = self
            .rollout_baseline_from_report(id, revision, baseline)
            .and_then(|baseline| baseline.comparison_input())
        else {
            return;
        };
        self.begin_text_export(
            text_export::Subject::SshGroupHealthRolloutSetup,
            move |file| rollout_setup::write(&report, policy, file),
            ctx,
        );
    }

    fn compare_group_health(&mut self, id: TabId, revision: u64, ctx: &ComponentContext<Self>) {
        let Some((current, owner)) = self
            .freeze_group_health(id, revision)
            .zip(self.keyboard.hwnd())
        else {
            return;
        };
        let Some(check) = self
            .host_group_mut(id)
            .and_then(|page| page.health_check.check.as_mut())
        else {
            return;
        };
        check.baseline_loading = true;
        check.status = None;
        let owner = owner.0 as usize;
        ctx.spawn_background_with_rejection(
            move |scope| {
                let load = || -> Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let Some(selected) =
                        file_picker::pick(owner, file_picker::Purpose::OpenSshGroupHealth)?
                    else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let baseline = Arc::new(report::Report::load(&selected.path)?);
                    Ok(Some(Box::new(comparison::Page::live(baseline, &current)?)))
                };
                message(
                    id,
                    Action::BaselineLoaded(revision, load().map_err(|error| format!("{error:#}"))),
                )
            },
            message(
                id,
                Action::BaselineLoaded(revision, Err("The baseline picker is unavailable".into())),
            ),
        );
    }

    fn inspect_group_health(
        &mut self,
        id: TabId,
        revision: u64,
        pane: u64,
        ctx: &ComponentContext<Self>,
    ) {
        let from_report = self.host_group_mut(id).is_some_and(|page| {
            page.health_check.revision == revision
                && page
                    .health_check
                    .check
                    .as_ref()
                    .is_some_and(|check| check.rows.iter().any(|row| row.pane == pane))
        });
        if !from_report {
            return;
        }
        if let Err(error) = self.group_health_target(pane) {
            if let Some(check) = self
                .host_group_mut(id)
                .and_then(|page| page.health_check.check.as_mut())
            {
                check.status = Some(format!("Could not open SSH Health. {error:#}"));
            }
            return;
        }
        self.focus_host_group_pane(id, pane, ctx);
        if self
            .tabs
            .active_id()
            .is_some_and(|active| self.tab_for_pane(pane) == Some(active))
        {
            self.health_action(crate::app::health::Action::Open, ctx);
        }
    }

    fn start_host_group_health(
        &mut self,
        id: TabId,
        expected: Option<BTreeSet<u64>>,
        rollout: Option<u64>,
        ctx: &ComponentContext<Self>,
    ) {
        let targets = self.host_group_targets();
        let Some(label) = self.tabs.get(id).map(|tab| tab.label.clone()) else {
            return;
        };
        let Some(page) = self.host_group_mut(id) else {
            return;
        };
        if page.health_check.findings.is_some() || page.health_check.rollout_restore_pending() {
            return;
        }
        let started_at = Local::now().fixed_offset();
        let shown = match selected_hosts(page, &targets, expected.as_ref()) {
            Ok(shown) => shown,
            Err(error) => {
                if rollout.is_some() {
                    page.health_check.reject_rollout(started_at, error);
                } else {
                    page.health_check.revision += 1;
                    page.health_check.check = Some(Check::start_error(started_at, error));
                }
                return;
            }
        };
        let compare_rollout = if let Some(revision) = rollout {
            let Some(baseline) = page
                .health_check
                .rollout_baseline
                .as_ref()
                .filter(|baseline| baseline.revision == revision)
            else {
                return;
            };
            if !baseline.matches(&shown) {
                page.health_check.reject_rollout(started_at,
                    "The checked, shown SSH hosts differ from the rollout baseline. Restore that selection or capture a new baseline.");
                return;
            }
            let Some(input) = baseline.comparison_input() else {
                return;
            };
            Some(input)
        } else {
            None
        };
        let mut sources = Vec::new();
        let mut rows = Vec::new();
        for target in shown {
            let reading = match self.group_health_target(target.pane) {
                Ok(source) => {
                    sources.push((target.pane, source));
                    None
                }
                Err(error) => Some(Err(format!("{error:#}"))),
            };
            rows.push(Row {
                pane: target.pane,
                names: target.names.clone(),
                profile: target.profile.clone(),
                reading,
            });
        }
        let Some(page) = self.host_group_mut(id) else {
            return;
        };
        if compare_rollout.is_some() {
            page.health_check.rollout_restore_error = None;
        }
        page.health_check.revision += 1;
        let revision = page.health_check.revision;
        let (cancel, stopped) = oneshot::channel();
        let has_sources = !sources.is_empty();
        let mut check = Check {
            started_at,
            completed_at: (!has_sources).then_some(started_at),
            rows,
            running: has_sources.then_some(cancel),
            status: None,
            baseline_loading: false,
            comparison: None,
            compare_rollout,
        };
        if !has_sources {
            check.finish_rollout(&label, page.health_check.order);
        }
        page.health_check.check = Some(check);
        if has_sources {
            ctx.spawn_background_with_rejection(
                move |_| {
                    let result = group::check_blocking(sources, stopped)
                        .map_err(|error| format!("{error:#}"));
                    message(id, Action::Finished(revision, result))
                },
                message(
                    id,
                    Action::Finished(
                        revision,
                        Err("Could not schedule the SSH group health check".into()),
                    ),
                ),
            );
        }
    }

    pub(in crate::app) fn control_retained_group_rollout(
        &self,
        id: TabId,
    ) -> Result<w11term::control::RetainedGroupRollout> {
        let Some(Page::HostGroup(page)) = self.tabs.get(id).map(|tab| &tab.page) else {
            anyhow::bail!("unknown SSH group tab {id} in this window");
        };
        let state = &page.health_check;
        anyhow::ensure!(
            !state.rollout_restore_pending(),
            "Wait for the retained rollout baseline to finish opening"
        );
        let baseline = state
            .rollout_baseline
            .as_ref()
            .context("This SSH group has no retained rollout baseline")?;
        let input = baseline
            .comparison_input()
            .context("Wait for the retained rollout policy to finish opening")?;
        let policy = input
            .policy
            .context("This rollout baseline has no retained policy")?;
        let targets = self.host_group_targets();
        let shown = selected_hosts(page, &targets, None).map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            baseline.matches(&shown),
            "The checked, shown SSH hosts differ from the retained rollout baseline"
        );
        input
            .report
            .match_rollout_roster(shown.iter().map(|target| target.names.address()))?;
        Ok(w11term::control::RetainedGroupRollout {
            baseline: input.report,
            policy,
            roster_token: group::snapshot_roster_token(
                shown
                    .iter()
                    .map(|target| (target.pane, target.names.address())),
            )?,
        })
    }

    pub(in crate::app) fn control_group_health_plan(
        &self,
        id: TabId,
    ) -> Result<group::SnapshotPlan, String> {
        let Some(AppTab {
            label,
            page: Page::HostGroup(page),
        }) = self.tabs.get(id)
        else {
            return Err(format!("unknown SSH group tab {id} in this window"));
        };
        let targets = self.host_group_targets();
        let hosts = selected_hosts(page, &targets, None)?;
        Ok(self.group_health_snapshot(label, hosts))
    }

    fn group_health_snapshot(&self, label: &str, hosts: Vec<&Target>) -> group::SnapshotPlan {
        let hosts = hosts
            .into_iter()
            .map(|target| group::SnapshotHost {
                pane_id: target.pane,
                name: target.names.label.clone(),
                profile: target.profile.clone(),
                endpoint: target.names.address().into(),
                source: self
                    .group_health_target(target.pane)
                    .map_err(|error| format!("{error:#}")),
            })
            .collect();
        group::SnapshotPlan {
            label: label.to_owned(),
            hosts,
        }
    }

    fn group_health_target(&self, pane: u64) -> Result<health::Target> {
        let entry = self
            .tab_for_pane(pane)
            .and_then(|id| self.tabs.get(id))
            .context("The pane closed")?;
        let Page::Terminal(live) = &entry.page else {
            anyhow::bail!("The pane closed");
        };
        let generation = live
            .session
            .health_connection_generation()
            .context("SSH is disconnected")?;
        live.session.health_target(generation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::host_groups::run_search::WindowRunScope;

    #[test]
    fn ascending_health_sorts_keep_exact_counts_and_uptime_before_missing_readings() {
        let now = Local::now().fixed_offset();
        let row = |pane, available: Option<u64>| Row {
            pane,
            names: filter::Names::new("web", "example.com", "ops", 22),
            profile: None,
            reading: Some(Ok(group::Reading {
                uptime_seconds: match pane {
                    1 | 5 => 12,
                    2 => u64::MAX,
                    3 => u64::MAX - 1,
                    _ => 0,
                },
                cpu_percent: Some(25),
                memory_used: 250,
                memory_total: 500,
                load_one_minute: 1.0,
                root_space: available.map(|available| health::Space {
                    total: u64::MAX,
                    used: u64::MAX - available,
                    available,
                }),
                root_inodes: match pane {
                    1 | 4 => health::Inodes::new(10, 0),
                    2 => health::Inodes::new(u64::MAX - 1, u64::MAX - 1),
                    3 => health::Inodes::new(u64::MAX - 1, u64::MAX - 2),
                    _ => None,
                },
                sampled_at: now,
            })),
        };
        let mut check = Check::empty(now);
        check.rows = vec![
            row(1, None),
            row(2, Some(u64::MAX)),
            row(3, Some(0)),
            row(4, Some(u64::MAX - 1)),
            row(5, Some(0)),
            row(6, None),
        ];
        check.rows[5].reading = Some(Err("offline".into()));
        let rows = check.ordered_rows(Order::RootAvailable);
        assert_eq!(
            rows.iter().map(|row| row.pane).collect::<Vec<_>>(),
            [3, 5, 4, 2, 1, 6]
        );
        assert!(
            rows[0]
                .caption()
                .contains("Root (/) 0 B available (100% used)")
        );
        assert!(rows[4].caption().contains("Root (/) unavailable"));
        check.completed_at = Some(now);
        let saved = check.document("Fleet", Order::RootAvailable).unwrap();
        let json = serde_json::to_value(saved).unwrap();
        assert_eq!(json["sort"], "root_available");
        assert_eq!(json["hosts"][0]["pane_id"], 3);
        let restored = report::Report::from_document(json).unwrap();
        assert!(
            restored.hosts()[0]
                .detail()
                .contains("Root (/) 0 B available (100% used)")
        );
        let rows = check.ordered_rows(Order::RootFreeInodes);
        assert_eq!(
            rows.iter().map(|row| row.pane).collect::<Vec<_>>(),
            [1, 4, 3, 2, 5, 6]
        );
        assert!(rows[0].caption().contains("inodes exhausted"));
        assert!(rows[4].caption().contains("inodes unavailable"));
        let saved = check.document("Fleet", Order::RootFreeInodes).unwrap();
        let json = serde_json::to_value(saved).unwrap();
        assert_eq!(json["sort"], "root_free_inodes");
        assert_eq!(json["hosts"][0]["pane_id"], 1);
        let restored = report::Report::from_document(json).unwrap();
        assert!(restored.hosts()[0].detail().contains("inodes exhausted"));

        let rows = check.ordered_rows(Order::ShortestUptime);
        assert_eq!(
            rows.iter().map(|row| row.pane).collect::<Vec<_>>(),
            [4, 1, 5, 3, 2, 6]
        );
        assert!(rows[0].caption().ends_with("Uptime 0s"));
        assert!(!rows[5].caption().contains("Uptime"));
        let saved = check.document("Fleet", Order::ShortestUptime).unwrap();
        let json = serde_json::to_value(saved).unwrap();
        assert_eq!(json["sort"], "shortest_uptime");
        assert_eq!(json["hosts"][0]["reading"]["uptime_seconds"], 0);
        let restored = report::Report::from_document(json).unwrap();
        assert!(restored.hosts()[1].detail().ends_with("Uptime 12s"));
    }

    #[test]
    fn open_health_check_blocks_group_command_and_window_run_navigation() {
        let mut group = HostGroup::default();
        let run = group
            .submit(
                SubmissionContent::Command("show".into()),
                Vec::new(),
                GroupTranscript::default(),
            )
            .id;

        group.health_check.rollout_restore = Some(Arc::new(()));
        assert!(group.can_view_run());
        assert!(group.can_open_window_run(WindowRunScope::All, run));
        group.health_check.rollout_restore = None;

        let started_at = Local::now().fixed_offset();
        group.health_check.check = Some(Check::empty(started_at));
        assert!(!group.can_view_run());
        assert!(!group.can_open_window_run(WindowRunScope::All, run));
        group.health_check.check = None;
        assert!(group.can_view_run());
        assert!(group.can_open_window_run(WindowRunScope::All, run));

        group.update_live_output(run, live_output::Action::Open);
        assert!(!group.can_view_run());
        assert!(group.can_open_window_run(WindowRunScope::ArmedOutputAlerts, run));
        group.health_check.check = Some(Check::empty(started_at));
        assert!(!group.can_open_window_run(WindowRunScope::ArmedOutputAlerts, run));
        group.health_check.check = None;
        assert!(group.can_open_window_run(WindowRunScope::ArmedOutputAlerts, run));
    }
}
