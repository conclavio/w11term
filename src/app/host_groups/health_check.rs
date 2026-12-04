use super::*;
use anyhow::{Context, Result};
use chrono::{DateTime, FixedOffset, Local};
use std::{io, sync::Arc};
use w11term::{
    diagnostic_text::bytes,
    ssh::health::{
        self,
        group::{
            self,
            comparison::{Comparison, Limits},
            report::{self, Sort as Order},
        },
    },
};

mod comparison;

pub(super) const MENU_LABEL: &str = "Check SSH Health…";
const SAVE_LABEL: &str = "Save Health report…";
const COMPARE_LABEL: &str = "Compare with baseline…";

#[derive(Default)]
pub(super) struct State {
    revision: u64,
    check: Option<Check>,
    order: Order,
}

const ORDERS: [Order; 4] = [Order::Roster, Order::Cpu, Order::Memory, Order::Load];

fn order_label(order: Order) -> &'static str {
    match order {
        Order::Roster => "Roster order",
        Order::Cpu => "Highest CPU",
        Order::Memory => "Highest RAM utilization",
        Order::Load => "Highest one-minute load",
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
}

struct Row {
    pane: u64,
    names: filter::Names,
    profile: Option<String>,
    reading: Option<Result<group::Reading, String>>,
}

pub enum Action {
    Open(BTreeSet<u64>),
    Refresh(u64),
    Cancel(u64),
    Back(u64),
    Sort(u64, usize),
    Inspect(u64, u64),
    Save(u64),
    Compare(u64),
    BaselineLoaded(u64, Result<Option<Arc<Comparison>>, String>),
    ChoosePolicy(u64),
    EditPolicy(u64, comparison::Edit),
    SavePolicyDraft(u64),
    PolicyLoaded(u64, Result<Option<(String, Limits)>, String>),
    ClearPolicy(u64),
    SavePolicyCheck(u64),
    CloseComparison(u64),
    Finished(u64, Result<group::Results, String>),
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

impl Check {
    fn ordered_rows(&self, order: Order) -> Vec<&Row> {
        let mut rows: Vec<_> = self.rows.iter().collect();
        if order != Order::Roster {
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
                self.status = Some(error);
                for row in &mut self.rows {
                    if row.reading.is_none() {
                        row.reading = Some(Err("No reading collected".into()));
                    }
                }
            }
        }
    }
}

impl Row {
    fn score(&self, order: Order) -> Option<f64> {
        let reading = self.reading.as_ref()?.as_ref().ok()?;
        match order {
            Order::Roster => None,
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
                    "CPU {cpu} · RAM {} / {}{utilization} · 1 min load {:.2} · {}",
                    bytes(reading.memory_used),
                    bytes(reading.memory_total),
                    reading.load_one_minute,
                    reading.sampled_at.format("%H:%M:%S")
                )
            }
        }
    }
}

impl State {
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
        let check = self.check.as_ref()?;
        let revision = self.revision;
        if let Some(comparison) = &check.comparison {
            return Some(comparison.view(id, revision, export_busy, ctx));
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
    pub(super) fn handle_host_group_health(
        &mut self,
        id: TabId,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Open(expected) => self.start_host_group_health(id, Some(expected), ctx),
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
            Action::ChoosePolicy(revision) => {
                self.pick_group_health_policy(id, revision, comparison::PolicyRequest::Open, ctx)
            }
            Action::SavePolicyDraft(revision) => {
                self.pick_group_health_policy(id, revision, comparison::PolicyRequest::Save, ctx)
            }
            Action::EditPolicy(revision, edit) => {
                if let Some(comparison) = self
                    .host_group_mut(id)
                    .and_then(|page| page.health_check.comparison_mut(revision))
                {
                    comparison.edit_policy(edit);
                }
            }
            Action::SavePolicyCheck(revision) => {
                self.save_group_health_policy_check(id, revision, ctx)
            }
            Action::BaselineLoaded(revision, result) => {
                if let Some(page) = self.host_group_by_id_mut(id)
                    && page.health_check.revision == revision
                    && let Some(check) = page.health_check.check.as_mut()
                    && std::mem::take(&mut check.baseline_loading)
                {
                    match result {
                        Ok(comparison) => check.comparison = comparison.map(comparison::Page::new),
                        Err(error) => {
                            check.status =
                                Some(format!("Could not compare Health reports. {error}"));
                        }
                    }
                }
            }
            Action::PolicyLoaded(revision, result) => {
                if let Some(comparison) = self
                    .host_group_by_id_mut(id)
                    .and_then(|page| page.health_check.comparison_mut(revision))
                {
                    comparison.finish_policy(result);
                }
            }
            Action::ClearPolicy(revision) => {
                if let Some(comparison) = self
                    .host_group_mut(id)
                    .and_then(|page| page.health_check.comparison_mut(revision))
                {
                    comparison.clear_policy();
                }
            }
            Action::Finished(revision, result) => {
                if let Some(page) = self.host_group_by_id_mut(id)
                    && page.health_check.revision == revision
                    && let Some(check) = page.health_check.check.as_mut()
                {
                    check.finish(result);
                }
            }
            Action::Refresh(revision)
            | Action::Cancel(revision)
            | Action::Back(revision)
            | Action::CloseComparison(revision) => {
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
                        self.start_host_group_health(id, None, ctx)
                    }
                    Action::Cancel(_) => check.finish(Err("Health check canceled".into())),
                    Action::Back(_) => page.health_check.check = None,
                    Action::CloseComparison(_)
                        if check
                            .comparison
                            .as_ref()
                            .is_some_and(|comparison| !comparison.policy_loading()) =>
                    {
                        check.comparison = None;
                    }
                    _ => {}
                }
            }
        }
    }

    fn pick_group_health_policy(
        &mut self,
        id: TabId,
        revision: u64,
        request: comparison::PolicyRequest,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() {
            return;
        }
        let Some(owner) = self.keyboard.hwnd() else {
            return;
        };
        let Some(file) = self
            .host_group_mut(id)
            .and_then(|page| page.health_check.comparison_mut(revision))
            .and_then(|comparison| comparison.begin_policy(request))
        else {
            return;
        };
        let owner = owner.0 as usize;
        ctx.spawn_background_with_rejection(
            move |scope| {
                let pick = || -> Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let purpose = match file {
                        comparison::PolicyFile::Open => {
                            file_picker::Purpose::OpenSshGroupHealthPolicy
                        }
                        comparison::PolicyFile::Save(_) => {
                            file_picker::Purpose::SaveSshGroupHealthPolicy
                        }
                    };
                    let Some(selected) = file_picker::pick(owner, purpose)? else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let name = selected
                        .path
                        .file_name()
                        .context("The policy needs a file name")?;
                    let name = w11term::diagnostic_text::safe_text(&name.to_string_lossy());
                    let limits = match file {
                        comparison::PolicyFile::Open => Limits::load_policy(&selected.path)?,
                        comparison::PolicyFile::Save(limits) => {
                            w11term::transcript::save_with(
                                &selected.path,
                                selected.overwrite,
                                |file| limits.write_policy(file),
                            )?;
                            limits
                        }
                    };
                    Ok(Some((name, limits)))
                };
                message(
                    id,
                    Action::PolicyLoaded(revision, pick().map_err(|error| format!("{error:#}"))),
                )
            },
            message(
                id,
                Action::PolicyLoaded(revision, Err("The policy picker is unavailable".into())),
            ),
        );
    }

    fn save_group_health_policy_check(
        &mut self,
        id: TabId,
        revision: u64,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() {
            return;
        }
        if let Some((comparison, limits)) = self
            .host_group_mut(id)
            .and_then(|page| page.health_check.comparison_mut(revision))
            .and_then(|page| page.policy_for_export())
        {
            self.begin_text_export(
                text_export::Subject::SshGroupHealthCheck,
                move |file| {
                    comparison
                        .check(&limits)
                        .map_err(io::Error::other)?
                        .write(file)
                },
                ctx,
            );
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
                    let baseline = report::Report::load(&selected.path)?;
                    Ok(Some(Arc::new(Comparison::new(&baseline, &current)?)))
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
        ctx: &ComponentContext<Self>,
    ) {
        let targets = self.host_group_targets();
        let Some(page) = self.host_group_mut(id) else {
            return;
        };
        let started_at = Local::now().fixed_offset();
        let shown = match selected_hosts(page, &targets, expected.as_ref()) {
            Ok(shown) => shown,
            Err(error) => {
                page.health_check.revision += 1;
                page.health_check.check = Some(Check {
                    started_at,
                    completed_at: None,
                    rows: Vec::new(),
                    running: None,
                    status: Some(error.into()),
                    baseline_loading: false,
                    comparison: None,
                });
                return;
            }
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
        page.health_check.revision += 1;
        let revision = page.health_check.revision;
        let (cancel, stopped) = oneshot::channel();
        let has_sources = !sources.is_empty();
        page.health_check.check = Some(Check {
            started_at,
            completed_at: (!has_sources).then_some(started_at),
            rows,
            running: has_sources.then_some(cancel),
            status: None,
            baseline_loading: false,
            comparison: None,
        });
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
        let hosts = selected_hosts(page, &targets, None)?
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
        Ok(group::SnapshotPlan {
            label: label.clone(),
            hosts,
        })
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
