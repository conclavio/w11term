use super::*;
use anyhow::{Context, Result};
use chrono::{DateTime, FixedOffset, Local, SecondsFormat};
use serde_json::{Value, json};
use std::io::{BufWriter, Write};
use w11term::{
    diagnostic_text::bytes,
    ssh::health::{self, group},
};

pub(super) const MENU_LABEL: &str = "Check SSH Health…";
const SAVE_LABEL: &str = "Save Health report…";

#[derive(Default)]
pub(super) struct State {
    revision: u64,
    check: Option<Check>,
    order: Order,
}

#[derive(Clone, Copy, Default, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Order {
    #[default]
    Roster,
    Cpu,
    Memory,
    Load,
}

impl Order {
    const OPTIONS: [Self; 4] = [Self::Roster, Self::Cpu, Self::Memory, Self::Load];

    fn label(self) -> &'static str {
        match self {
            Self::Roster => "Roster order",
            Self::Cpu => "Highest CPU",
            Self::Memory => "Highest RAM utilization",
            Self::Load => "Highest one-minute load",
        }
    }

    fn score(self, row: &Row) -> Option<f64> {
        let reading = row.reading.as_ref()?.as_ref().ok()?;
        match self {
            Self::Roster => None,
            Self::Cpu => reading.cpu_percent.map(f64::from),
            Self::Memory => memory_percent(reading),
            Self::Load => Some(reading.load_one_minute),
        }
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
    Finished(u64, Result<group::Results, String>),
}

fn message(id: TabId, action: Action) -> Message {
    Message::HostGroup(super::Action::HealthCheck(id, action))
}

impl Check {
    fn ordered_rows(&self, order: Order) -> Vec<&Row> {
        let mut rows: Vec<_> = self.rows.iter().collect();
        if order != Order::Roster {
            // Break ties in roster order and keep missing values below measured ones.
            rows.sort_by(
                |left, right| match (order.score(right), order.score(left)) {
                    (Some(right), Some(left)) => right.total_cmp(&left),
                    (right, left) => right.is_some().cmp(&left.is_some()),
                },
            );
        }
        rows
    }

    fn document(&self, group: &str, order: Order) -> Option<Value> {
        let completed_at = self.completed_at?;
        let hosts = self
            .ordered_rows(order)
            .into_iter()
            .map(Row::document)
            .collect::<Option<Vec<_>>>()?;
        Some(json!({
            "kind": "w11term-ssh-group-health",
            "schema_version": 1,
            "group": group,
            "started_at": stamp(self.started_at),
            "completed_at": stamp(completed_at),
            "sort": order,
            "hosts": hosts,
        }))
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

fn stamp(timestamp: DateTime<FixedOffset>) -> String {
    timestamp.to_rfc3339_opts(SecondsFormat::Millis, false)
}

impl Row {
    fn document(&self) -> Option<Value> {
        let (status, reading, error) = match self.reading.as_ref()? {
            Ok(reading) => (
                "sampled",
                Some(json!({
                    "sampled_at": stamp(reading.sampled_at),
                    "cpu_percent": reading.cpu_percent,
                    "memory_used_bytes": reading.memory_used,
                    "memory_total_bytes": reading.memory_total,
                    "load_one_minute": reading.load_one_minute,
                })),
                None,
            ),
            Err(error) => ("error", None, Some(error)),
        };
        Some(json!({
            "pane_id": self.pane,
            "name": self.names.label,
            "profile": self.profile,
            "endpoint": self.names.address(),
            "status": status,
            "reading": reading,
            "error": error,
        }))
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
    pub(super) fn view(
        &self,
        id: TabId,
        export_busy: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let check = self.check.as_ref()?;
        let revision = self.revision;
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
        let can_save = check.completed_at.is_some() && !export_busy;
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
                .items_source(Order::OPTIONS.map(Order::label))
                .selected_index(Order::OPTIONS.iter().position(|order| *order == self.order))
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
                                    .is_enabled(can_save)
                                    .on_click(
                                        ctx.callback(move |_| message(id, Action::Save(revision))),
                                    )
                                    .content(SAVE_LABEL),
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
                    && let Some(&order) = Order::OPTIONS.get(index)
                {
                    page.health_check.order = order;
                }
            }
            Action::Inspect(revision, pane) => self.inspect_group_health(id, revision, pane, ctx),
            Action::Save(revision) => self.save_group_health(id, revision, ctx),
            Action::Finished(revision, result) => {
                if let Some(page) = self.host_group_by_id_mut(id)
                    && page.health_check.revision == revision
                    && let Some(check) = page.health_check.check.as_mut()
                {
                    check.finish(result);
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
                        self.start_host_group_health(id, None, ctx)
                    }
                    Action::Cancel(_) => check.finish(Err("Health check canceled".into())),
                    Action::Back(_) => page.health_check.check = None,
                    _ => {}
                }
            }
        }
    }

    fn save_group_health(&mut self, id: TabId, revision: u64, ctx: &ComponentContext<Self>) {
        if self.tabs.active_id() != Some(id) || self.export.pending.is_some() {
            return;
        }
        let Some(AppTab {
            label,
            page: Page::HostGroup(page),
        }) = self.tabs.get(id)
        else {
            return;
        };
        let state = &page.health_check;
        if state.revision == revision
            && let Some(check) = state.check.as_ref()
            && let Some(report) = check.document(label, state.order)
        {
            self.begin_text_export(
                text_export::Subject::SshGroupHealth,
                move |file| {
                    let mut file = BufWriter::new(file);
                    serde_json::to_writer_pretty(&mut file, &report)?;
                    file.write_all(b"\n")?;
                    file.flush()
                },
                ctx,
            );
        }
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
        let selected = page.selected_shown(&targets);
        let started_at = Local::now().fixed_offset();
        let error = if expected
            .as_ref()
            .is_some_and(|expected| *expected != selected)
        {
            Some("The checked hosts changed. Choose Check SSH Health again.".to_owned())
        } else if selected.is_empty() {
            Some("Check at least one shown host to collect SSH Health readings.".to_owned())
        } else {
            None
        };
        if let Some(error) = error {
            page.health_check.check = Some(Check {
                started_at,
                completed_at: None,
                rows: Vec::new(),
                running: None,
                status: Some(error),
            });
            return;
        }
        let mut shown: Vec<_> = page
            .shown(&targets)
            .filter(|target| selected.contains(&target.pane))
            .collect();
        page.sort_shown(&mut shown);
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
