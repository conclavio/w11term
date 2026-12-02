use super::*;
use std::{num::NonZeroUsize, path::PathBuf};
use w11term::{
    diagnostic_history::Kind,
    diagnostic_text::{bytes, safe_text},
    sftp::TransferCancel,
    ssh::health::saved::history::oom_bundle::{
        Journal, Summary,
        compare::{Comparison, Group, Occurrences},
    },
};

pub(super) const TITLE: &str = "SSH OOM evidence comparison";
const PAGE_SIZE: usize = 12;
const SIDES: [&str; 2] = ["Before", "After"];

pub enum Action {
    Loaded(Arc<()>, Result<Option<Box<Browser>>, String>),
    Swap(Arc<()>),
    Page(Arc<()>, usize),
    OpenJournal(Arc<()>, usize, Option<NonZeroUsize>),
}

pub(super) enum State {
    Loading(Pending),
    Ready(Box<Browser>),
    Failed(String),
}

pub(super) struct Pending {
    visit: Arc<()>,
    cancel: TransferCancel,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub struct Browser {
    visit: Arc<()>,
    paths: [PathBuf; 2],
    journals: [Arc<Journal>; 2],
    report: Comparison,
    page: usize,
}

fn message(action: Action) -> Message {
    Message::Health(super::Action::OomComparison(action))
}

impl State {
    pub(super) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading(pending) => Some(pending.visit.clone()),
            _ => None,
        }
    }

    pub(super) fn view(&self, enabled: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let (body, action) = match self {
            Self::Loading(_) => (caption("Verifying both OOM evidence bundles…").into(), None),
            Self::Failed(error) => (caption(&safe_text(error)).into(), None),
            Self::Ready(browser) => {
                let visit = browser.visit.clone();
                let swap = saved::comparison_button(
                    "Swap Before and After OOM evidence",
                    "\u{e8ab}",
                    enabled,
                    ctx.callback(move |_| message(Action::Swap(visit.clone()))),
                );
                (browser.view(enabled, ctx), Some(swap))
            }
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        TITLE,
                        "Close SSH OOM evidence comparison",
                        ctx.callback(|_| Message::Health(super::Action::Close)),
                        action,
                        None,
                        ctx,
                    )),
                Border::new()
                    .grid_row(1)
                    .padding(Thickness::new(10.0, 0.0, 10.0, 10.0))
                    .content(ScrollViewer::new().content(body)),
            ))
    }
}

impl Browser {
    fn open(visit: Arc<()>, paths: [PathBuf; 2], cancel: &TransferCancel) -> anyhow::Result<Self> {
        let (report, journals) = Comparison::open([&paths[0], &paths[1]], cancel)?;
        Ok(Self {
            visit,
            paths,
            journals: journals.map(Arc::new),
            report,
            page: 0,
        })
    }

    pub(super) fn renew(&mut self) {
        self.visit = Arc::new(());
    }

    fn pages(&self) -> usize {
        self.report.groups.len().div_ceil(PAGE_SIZE).max(1)
    }

    fn view(&self, enabled: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let pages = self.pages();
        let first = self.page * PAGE_SIZE;
        let rows = self
            .report
            .groups
            .iter()
            .skip(first)
            .take(PAGE_SIZE)
            .enumerate()
            .map(|(index, group)| {
                KeyedView::new(
                    format!("group-{}", first + index),
                    self.group(group, enabled, ctx),
                )
            });
        let coverage = if self.report.groups_complete {
            format!("Victim groups · {}", self.report.groups.len())
        } else {
            format!(
                "Victim groups · {} · Group counts are partial",
                self.report.groups.len()
            )
        };
        let navigation = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(6.0)
            .children((
                self.page_button(
                    "Previous victim groups",
                    self.page.saturating_sub(1),
                    enabled && self.page > 0,
                    ctx,
                ),
                caption(&format!("Page {} of {pages}", self.page + 1)),
                self.page_button(
                    "Next victim groups",
                    self.page + 1,
                    enabled && self.page + 1 < pages,
                    ctx,
                ),
            ));
        StackPanel::new().spacing(8.0).keyed_children(
            [
                KeyedView::new("before", self.capture(0, &self.report.before, enabled, ctx)),
                KeyedView::new("after", self.capture(1, &self.report.after, enabled, ctx)),
                KeyedView::new("coverage", caption(&coverage)),
            ]
            .into_iter()
            .chain((pages > 1).then(|| KeyedView::new("navigation", navigation)))
            .chain(rows),
        )
    }

    fn page_button(
        &self,
        label: &str,
        page: usize,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let visit = self.visit.clone();
        Button::new()
            .is_enabled(enabled)
            .on_click(ctx.callback(move |_| message(Action::Page(visit.clone(), page))))
            .content(label)
    }

    fn journal_button(
        &self,
        side: usize,
        line: Option<NonZeroUsize>,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let label = match line {
            Some(line) => format!("Open {} OOM journal line {line}", SIDES[side]),
            None => format!("Open {} OOM journal", SIDES[side]),
        };
        let visit = self.visit.clone();
        saved::comparison_button(
            &label,
            "\u{e7c3}",
            enabled,
            ctx.callback(move |_| message(Action::OpenJournal(visit.clone(), side, line))),
        )
    }

    fn capture(
        &self,
        side: usize,
        summary: &Summary,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let name = SIDES[side];
        let evidence = &summary.evidence;
        let increase = &evidence.oom_increase;
        let journal = &summary.journal;
        let ungrouped = [
            self.report.ungrouped_before_records,
            self.report.ungrouped_after_records,
        ][side];
        let path = &self.paths[side];
        let file = safe_text(
            &path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy(),
        );
        let rows = [
            Some(format!("{name} · {file}")),
            Some(format!("{} · Boot {}", evidence.endpoint, evidence.boot_id)),
            Some(format!(
                "{} to {}",
                local_time(&increase.from),
                local_time(&increase.observed_at)
            )),
            Some(format!(
                "{name} observed kernel OOM kills · {}",
                increase.kills
            )),
            Some(format!(
                "{name} recognized kill records · {}",
                journal.recognized_kill_records
            )),
            (ungrouped > 0).then(|| format!("{ungrouped} records outside the group limit")),
            (journal.oversized_lines > 0)
                .then(|| format!("{} oversized lines skipped", journal.oversized_lines)),
        ];
        StackPanel::new().spacing(3.0).keyed_children(
            rows.into_iter()
                .enumerate()
                .filter_map(|(index, text)| {
                    text.map(|text| KeyedView::new(format!("detail-{index}"), caption(&text)))
                })
                .chain([KeyedView::new(
                    "journal",
                    self.journal_button(side, None, enabled, ctx),
                )]),
        )
    }

    fn group(&self, group: &Group, enabled: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let victim = &group.victim;
        let label = format!("{} · {}", victim.task, victim.scope.label());
        let detail = [
            victim
                .limit_cgroup
                .as_ref()
                .map(|path| format!("OOM limit cgroup {path}")),
            victim
                .task_cgroup
                .as_ref()
                .map(|path| format!("Task cgroup {path}")),
        ];
        let limits = [&group.before, &group.after]
            .into_iter()
            .enumerate()
            .flat_map(|(side, observation)| {
                observation.cgroup_limits.iter().map(move |limit| {
                    let name = SIDES[side];
                    KeyedView::new(
                        format!("limit-{name}-{}", limit.line),
                        StackPanel::new().spacing(2.0).children((
                            caption(&format!("{name} first dump · {}", oom::limit_label(limit))),
                            self.journal_button(side, Some(limit.line), enabled, ctx),
                        )),
                    )
                })
            });
        StackPanel::new().spacing(2.0).keyed_children(
            [KeyedView::new("task", caption(&label))]
                .into_iter()
                .chain(detail.into_iter().enumerate().filter_map(|(index, value)| {
                    value.map(|value| KeyedView::new(format!("cgroup-{index}"), caption(&value)))
                }))
                .chain([KeyedView::new(
                    "counts",
                    caption(&format!(
                        "{} · {}",
                        counts("Before", &group.before),
                        counts("After", &group.after)
                    )),
                )])
                .chain(limits)
                .chain(
                    [&group.before, &group.after]
                        .into_iter()
                        .enumerate()
                        .filter_map(|(side, values)| {
                            let line = values.first_line?;
                            Some(KeyedView::new(
                                SIDES[side],
                                self.journal_button(side, Some(line), enabled, ctx),
                            ))
                        }),
                ),
        )
    }
}

fn counts(label: &str, observations: &Occurrences) -> String {
    match observations.peak_rss_bytes {
        Some(rss) => format!("{label} {} · Peak RSS {}", observations.records, bytes(rss)),
        None => format!("{label} {}", observations.records),
    }
}

fn local_time(stamp: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(stamp).map_or_else(
        |_| safe_text(stamp),
        |time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S%.3f %:z")
                .to_string()
        },
    )
}

impl TerminalApp {
    pub(in crate::app) fn compare_saved_oom_evidence(
        &mut self,
        paths: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        self.health.open = true;
        let visit = Arc::new(());
        let cancel = TransferCancel::default();
        self.health.saved = Some(saved::ViewState::OomComparison(State::Loading(Pending {
            visit: visit.clone(),
            cancel: cancel.clone(),
        })));
        let rejected = message(Action::Loaded(
            visit.clone(),
            Err("OOM comparison worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = if cancel.is_cancelled() {
                    Ok(None)
                } else {
                    Browser::open(visit.clone(), paths, &cancel)
                        .map(|value| Some(Box::new(value)))
                        .map_err(|error| format!("{error:#}"))
                };
                message(Action::Loaded(visit, result))
            },
            rejected,
        );
        true
    }

    pub(super) fn oom_comparison_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        if let Action::Loaded(visit, result) = action {
            self.diagnostic_control.finish(&visit, &result);
            if !matches!(&self.health.saved, Some(saved::ViewState::OomComparison(State::Loading(pending)))
                if Arc::ptr_eq(&pending.visit, &visit))
            {
                return;
            }
            let state = match result {
                Ok(Some(browser)) => {
                    let [before, after] = &browser.paths;
                    self.remember_diagnostic_comparison(
                        Kind::HealthOomEvidence,
                        [vec![before.clone()], vec![after.clone()]],
                        ctx,
                    );
                    State::Ready(browser)
                }
                Ok(None) => State::Failed("OOM evidence comparison was canceled".into()),
                Err(error) => State::Failed(error),
            };
            self.health.saved = Some(saved::ViewState::OomComparison(state));
            return;
        }
        let Some(saved::ViewState::OomComparison(State::Ready(browser))) = &mut self.health.saved
        else {
            return;
        };
        if self.export.pending.is_some() {
            return;
        }
        match action {
            Action::Swap(visit) if Arc::ptr_eq(&browser.visit, &visit) => {
                browser.paths.swap(0, 1);
                browser.journals.swap(0, 1);
                browser.report.swap();
                browser.renew();
            }
            Action::Page(visit, page)
                if Arc::ptr_eq(&browser.visit, &visit) && page < browser.pages() =>
            {
                browser.page = page;
            }
            Action::OpenJournal(visit, side, line)
                if Arc::ptr_eq(&browser.visit, &visit) && side < SIDES.len() =>
            {
                let path = browser.paths[side].clone();
                let journal = browser.journals[side].clone();
                if let Some(saved::ViewState::OomComparison(State::Ready(browser))) =
                    self.health.saved.take()
                {
                    self.inspect_oom_comparison_journal(browser, path, journal, line, ctx);
                }
            }
            _ => (),
        }
    }
}
