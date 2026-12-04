use super::*;
use anyhow::{Context, Result};
use w11term::{
    diagnostic_text::bytes,
    ssh::health::{self, group},
};

pub(super) const MENU_LABEL: &str = "Check SSH Health…";

#[derive(Default)]
pub(super) struct State {
    revision: u64,
    check: Option<Check>,
}

struct Check {
    rows: Vec<Row>,
    running: Option<oneshot::Sender<()>>,
    status: Option<String>,
}

struct Row {
    pane: u64,
    name: String,
    reading: Option<Result<group::Reading, String>>,
}

pub enum Action {
    Open(BTreeSet<u64>),
    Refresh(u64),
    Cancel(u64),
    Back(u64),
    Finished(u64, Result<group::Results, String>),
}

fn message(id: TabId, action: Action) -> Message {
    Message::HostGroup(super::Action::HealthCheck(id, action))
}

impl Check {
    fn finish(&mut self, results: Result<group::Results, String>) {
        if self.running.take().is_none() {
            return;
        }
        match results {
            Ok(results) => {
                let mut results: BTreeMap<_, _> = results.into_iter().collect();
                for row in &mut self.rows {
                    if let Some(reading) = results.remove(&row.pane) {
                        row.reading = Some(reading);
                    }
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
    fn caption(&self) -> String {
        match &self.reading {
            None => "Waiting for readings…".into(),
            Some(Err(error)) => error.clone(),
            Some(Ok(reading)) => {
                let cpu = reading
                    .cpu_percent
                    .map_or_else(|| "Unavailable".into(), |cpu| format!("{cpu}%"));
                format!(
                    "CPU {cpu} · RAM {} / {} · 1 min load {:.2} · {}",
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
    pub(super) fn view(&self, id: TabId, ctx: &ViewContext<TerminalApp>) -> Option<View> {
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
        let rows = check
            .rows
            .iter()
            .map(|row| {
                KeyedView::new(
                    row.pane,
                    StackPanel::new().spacing(4.0).children((
                        TextBlock::new()
                            .text(&row.name)
                            .text_wrapping(TextWrapping::Wrap),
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
                            )),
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
                name: target.name.clone(),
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
