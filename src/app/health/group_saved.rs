use super::{group_comparison, saved::ViewState, *};
use w11term::{
    diagnostic_history::Kind,
    diagnostic_text::safe_text,
    ssh::health::{
        group::{
            comparison::{Comparison, SavedCheck, VerdictComparison},
            report::Report,
            rollout_setup::{self, NamedPolicy},
            watch::{
                JournalWindow,
                evidence::{
                    WatchDocument,
                    comparison::{self as watch_evidence, Comparison as WatchComparison},
                },
            },
        },
        log_snapshot::WatchRound,
    },
};

use crate::app::openrouter_assistance::watch::{Location as WatchLocation, Point as WatchPoint};
mod verdict;
use verdict::Verdict;
mod verdict_pair;
use verdict_pair::VerdictPair;
mod journal_fields;
mod journal_pane;
mod journal_window;
mod launch;
mod rollout;
mod watch;
use watch::Watch;
mod watch_pair;
use watch_pair::{
    ComparisonAction as WatchComparisonUpdate, Export as WatchExport, HostFilterAction,
    InspectAction as WatchInspect, Source as WatchSource, WatchPair,
};

const REPORT_TITLE: &str = "Saved SSH group Health report";
const ROLLOUT_TITLE: &str = "Saved SSH group Health rollout setup";
const COMPARISON_TITLE: &str = "SSH group Health comparison";
const CHECK_TITLE: &str = "Saved SSH group Health check report";
const CHECK_PAIR_TITLE: &str = "SSH group Health verdict comparison";
const WATCH_TITLE: &str = "Saved SSH group Health watch";
const WATCH_PAIR_TITLE: &str = "SSH group Health watch comparison";

enum Input {
    Report(PathBuf),
    RolloutSetup(PathBuf),
    Pair([PathBuf; 2]),
    Check(PathBuf),
    CheckPair([PathBuf; 2]),
    Watch(PathBuf),
    WatchPair(WatchSource),
    RepeatedWatch {
        original: Arc<WatchDocument>,
        repeat: Box<group_comparison::WatchCapture>,
        shared_policy: Option<NamedPolicy>,
    },
}

#[derive(Clone, Copy)]
pub(super) enum Screen {
    Report,
    RolloutSetup,
    Pair,
    Check,
    CheckPair,
    Watch,
    WatchPair,
}

pub enum RolloutSource {
    File(PathBuf),
    Watch(Box<WatchSetupOrigin>),
}

pub struct WatchSetupOrigin {
    label: String,
    previous: State,
}

pub enum Loaded {
    Report {
        path: PathBuf,
        report: Arc<Report>,
    },
    RolloutSetup {
        source: RolloutSource,
        baseline: Arc<Report>,
        policy: NamedPolicy,
        review: Option<rollout::Review>,
    },
    Comparison {
        paths: [PathBuf; 2],
        page: Box<group_comparison::Page>,
    },
    Check {
        path: PathBuf,
        verdict: Verdict,
    },
    CheckPair {
        paths: [PathBuf; 2],
        pair: VerdictPair,
    },
    Watch {
        path: PathBuf,
        watch: Box<Watch>,
        return_to_comparison: Option<Box<log_comparison::Browser>>,
    },
    WatchPair {
        source: WatchSource,
        pair: Box<WatchPair>,
    },
}

pub struct JournalWatch {
    path: PathBuf,
    watch: Box<Watch>,
    recent_kind: Option<Kind>,
}

impl JournalWatch {
    pub(super) fn open(
        path: PathBuf,
        attachment: Option<&Path>,
        provenance: &WatchRound,
        endpoint: &str,
    ) -> anyhow::Result<Self> {
        let source = match attachment {
            Some(file) => WatchDocument::open_attached_journal_source(file, provenance, endpoint)?,
            None => WatchDocument::open_journal_source(&path, provenance, endpoint)?,
        };
        let recent_kind = attachment.is_none().then_some(if source.from_comparison {
            Kind::GroupHealthWatchComparison
        } else {
            Kind::GroupHealthWatch
        });
        let target = watch::RoundFocus {
            round_index: source.round_index,
            host_index: Some(source.host_index),
        };
        Ok(Self {
            path,
            watch: Box::new(Watch::at_round(Arc::new(source.document), target)?),
            recent_kind,
        })
    }
}

pub enum Action {
    Loaded(Arc<()>, Result<Option<Loaded>, String>),
    RolloutReview(Arc<()>, rollout::ReviewAction),
    Filter(Arc<()>, usize),
    ChangesOnly(Arc<()>, bool),
    WatchRound(Arc<()>, usize),
    WatchJournalWindow(Arc<()>, JournalWindow),
    WatchSelectJournalPane(Arc<()>, watch::JournalPaneRequest),
    WatchRoundJournalCompare(Arc<()>, watch::JournalComparisonAction),
    WatchLogBack(Arc<()>),
    WatchJournal(Arc<()>, watch::JournalRequest),
    WatchHostHistory(Arc<()>, watch::HistoryAction),
    WatchHostHistoryExport(Arc<()>),
    WatchHistorySelectJournalPane(Arc<()>, watch_pair::JournalRequest),
    WatchHistoryJournals(Arc<()>, watch_pair::JournalRequest),
    WatchHistoryFindServices(Arc<()>, watch_pair::JournalRequest),
    WatchHistoryChooseService(Arc<()>, watch_pair::JournalRequest, String),
    WatchReview(Arc<()>, u64),
    WatchHostFilter(Arc<()>, HostFilterAction),
    WatchSetupReview(Arc<()>, String),
    WatchSetupBack(Arc<()>),
    WatchSetupExport(Arc<()>),
    WatchRepeat(Arc<()>, watch::RepeatAction),
    WatchPolicy(Arc<()>, watch::PolicyAction),
    WatchComparisonUpdate(Arc<()>, WatchComparisonUpdate),
    WatchExport(Arc<()>, WatchExport),
    WatchInspect(WatchInspect),
}

pub(super) enum State {
    Loading { ticket: Arc<()>, screen: Screen },
    Ready { visit: Arc<()>, loaded: Loaded },
    Failed { error: String, screen: Screen },
}

impl Input {
    fn screen(&self) -> Screen {
        match self {
            Self::Report(_) => Screen::Report,
            Self::RolloutSetup(_) => Screen::RolloutSetup,
            Self::Pair(_) => Screen::Pair,
            Self::Check(_) => Screen::Check,
            Self::CheckPair(_) => Screen::CheckPair,
            Self::Watch(_) => Screen::Watch,
            Self::WatchPair(_) | Self::RepeatedWatch { .. } => Screen::WatchPair,
        }
    }

    fn load(self) -> anyhow::Result<Loaded> {
        match self {
            Self::Report(path) => {
                let report = Arc::new(Report::load(&path)?);
                Ok(Loaded::Report { path, report })
            }
            Self::RolloutSetup(path) => {
                let (baseline, policy) = rollout_setup::load_setup(&path)?;
                Ok(Loaded::RolloutSetup {
                    source: RolloutSource::File(path),
                    baseline: Arc::new(baseline),
                    policy,
                    review: None,
                })
            }
            Self::Pair(paths) => {
                let comparison = Arc::new(Comparison::open(&paths[0], &paths[1])?);
                let page = Box::new(group_comparison::Page::new(comparison, Some(paths.clone())));
                Ok(Loaded::Comparison { paths, page })
            }
            Self::Check(path) => {
                let verdict = Verdict::new(SavedCheck::load(&path)?);
                Ok(Loaded::Check { path, verdict })
            }
            Self::CheckPair(paths) => {
                let pair = VerdictPair::new(VerdictComparison::open(&paths[0], &paths[1])?);
                Ok(Loaded::CheckPair { paths, pair })
            }
            Self::Watch(path) => {
                let watch = Box::new(Watch::new(Arc::new(WatchDocument::load(&path)?)));
                Ok(Loaded::Watch {
                    path,
                    watch,
                    return_to_comparison: None,
                })
            }
            Self::WatchPair(source) => {
                let pair = Box::new(WatchPair::new(source.open()?));
                Ok(Loaded::WatchPair { source, pair })
            }
            Self::RepeatedWatch {
                original,
                repeat,
                shared_policy,
            } => Self::WatchPair(WatchSource::Documents(
                [original, repeat.document()?],
                shared_policy,
            ))
            .load(),
        }
    }
}

impl State {
    pub(super) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading { ticket, .. } => Some(ticket.clone()),
            _ => None,
        }
    }

    pub(super) fn title(&self) -> &'static str {
        let screen = match self {
            Self::Loading { screen, .. } | Self::Failed { screen, .. } => *screen,
            Self::Ready { loaded, .. } => match loaded {
                Loaded::Report { .. } => Screen::Report,
                Loaded::RolloutSetup { .. } => Screen::RolloutSetup,
                Loaded::Comparison { .. } => Screen::Pair,
                Loaded::Check { .. } => Screen::Check,
                Loaded::CheckPair { .. } => Screen::CheckPair,
                Loaded::Watch { .. } => Screen::Watch,
                Loaded::WatchPair { .. } => Screen::WatchPair,
            },
        };
        match screen {
            Screen::Report => REPORT_TITLE,
            Screen::RolloutSetup => ROLLOUT_TITLE,
            Screen::Pair => COMPARISON_TITLE,
            Screen::Check => CHECK_TITLE,
            Screen::CheckPair => CHECK_PAIR_TITLE,
            Screen::Watch => WATCH_TITLE,
            Screen::WatchPair => WATCH_PAIR_TITLE,
        }
    }

    pub(super) fn view(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let export_busy = app.export.pending.is_some();
        let mut actions = None;
        let mut back = None;
        let mut body_key = "body";
        let body = match self {
            Self::Loading { .. } => caption("Opening saved SSH group Health data…").into(),
            Self::Failed { error, .. } => caption(&safe_text(error)).into(),
            Self::Ready { visit, loaded } => match loaded {
                Loaded::Comparison { page, .. } => {
                    return page.view(
                        &group_comparison::Target::Saved(visit.clone()),
                        export_busy,
                        ctx,
                    );
                }
                Loaded::Report { path, report } => StackPanel::new().spacing(12.0).children((
                    caption(&safe_text(&path.to_string_lossy())),
                    caption(&report.caption()),
                    report_rows(report),
                )),
                Loaded::RolloutSetup {
                    source,
                    baseline,
                    policy,
                    review,
                } => {
                    if let Some(review) = review {
                        body_key = "rollout-review";
                        back = Some((
                            "Back to saved rollout setup",
                            rollout::callback(visit, rollout::ReviewAction::Back, ctx),
                        ));
                        review.view(app, visit, policy, ctx)
                    } else {
                        let source_text = match source {
                            RolloutSource::File(path) => path.to_string_lossy(),
                            RolloutSource::Watch(origin) => {
                                let visit = visit.clone();
                                back = Some((
                                    "Back to saved watch",
                                    ctx.callback(move |_| {
                                        Message::Health(super::Action::GroupSaved(
                                            Action::WatchSetupBack(visit.clone()),
                                        ))
                                    }),
                                ));
                                std::borrow::Cow::Borrowed(origin.label.as_str())
                            }
                        };
                        StackPanel::new().spacing(12.0).children((
                            caption(&safe_text(&source_text)),
                            caption(&format!(
                                "Baseline · {} · {} of {} hosts sampled",
                                baseline.caption(),
                                baseline.sampled_hosts(),
                                baseline.hosts().len()
                            )),
                            caption(&format!("Policy · {}", policy.name)),
                            caption(&format!("Limits · {}", policy.limits_caption())),
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(6.0)
                                .children((
                                    Button::new()
                                        .on_click(rollout::callback(
                                            visit,
                                            rollout::ReviewAction::ReviewProfiles,
                                            ctx,
                                        ))
                                        .content("Open new SSH group…"),
                                    if app.saved_rollout_groups().is_empty() {
                                        View::empty()
                                    } else {
                                        Button::new()
                                            .on_click(rollout::callback(
                                                visit,
                                                rollout::ReviewAction::Open,
                                                ctx,
                                            ))
                                            .content("Use in SSH group…")
                                    },
                                )),
                            report_rows(baseline),
                        ))
                    }
                }
                Loaded::Check { path, verdict } => StackPanel::new().spacing(12.0).children((
                    caption(&safe_text(&path.to_string_lossy())),
                    verdict.view(visit, ctx),
                )),
                Loaded::CheckPair { paths, pair } => pair.view(paths, visit, ctx),
                Loaded::Watch {
                    path,
                    watch,
                    return_to_comparison,
                } => {
                    if return_to_comparison.is_some() {
                        let visit = Arc::clone(visit);
                        back = Some((
                            "Back to SSH log comparison",
                            ctx.callback(move |_| {
                                Message::Health(super::Action::GroupSaved(Action::WatchLogBack(
                                    Arc::clone(&visit),
                                )))
                            }),
                        ));
                    }
                    watch.view(&path.to_string_lossy(), visit, !export_busy, app, ctx)
                }
                Loaded::WatchPair { source, pair } => {
                    if let Some((inspection, label, go_back)) =
                        pair.inspection_view(!export_busy, app, ctx)
                    {
                        body_key = label;
                        back = Some((label, go_back));
                        inspection
                    } else {
                        if matches!(source, WatchSource::Documents(..)) {
                            back = Some((
                                "Back to repeated watch",
                                ctx.callback(|_| Message::Health(super::Action::Close)),
                            ));
                        }
                        actions = Some(pair.actions(visit, !export_busy, ctx));
                        pair.view(source, visit, !export_busy, ctx)
                    }
                }
            },
        };
        Grid::new()
            .margin(12.0)
            .row_spacing(12.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .keyed_children([
                KeyedView::new(
                    "header",
                    diagnostics::header_with_action(
                        self.title(),
                        "Close saved SSH group Health",
                        ctx.callback(|_| Message::Health(super::Action::Close)),
                        actions,
                        back,
                        ctx,
                    ),
                ),
                KeyedView::new(body_key, ScrollViewer::new().grid_row(1).content(body)),
            ])
    }
}

fn report_rows(report: &Arc<Report>) -> ItemsRepeater {
    let report = Arc::clone(report);
    let count = report.hosts().len();
    ItemsRepeater::new().virtual_source(VirtualSource::new(
        count as u64,
        count,
        |index| index,
        move |index| {
            let host = &report.hosts()[index];
            StackPanel::new()
                .margin(Thickness::new(0.0, 0.0, 0.0, 12.0))
                .spacing(4.0)
                .children((caption(&host.title()), caption(&host.detail())))
        },
    ))
}

impl TerminalApp {
    pub(super) fn show_journal_source_watch(
        &mut self,
        source: JournalWatch,
        comparison: Box<log_comparison::Browser>,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(kind) = source.recent_kind {
            self.remember_diagnostic(kind, [source.path.clone()], ctx);
        }
        self.health.saved = Some(ViewState::GroupHealth(State::Ready {
            visit: Arc::new(()),
            loaded: Loaded::Watch {
                path: source.path,
                watch: source.watch,
                return_to_comparison: Some(comparison),
            },
        }));
    }

    fn return_to_source_log_comparison(&mut self, expected: &Arc<()>) {
        let Some(ViewState::GroupHealth(State::Ready {
            visit,
            loaded:
                Loaded::Watch {
                    return_to_comparison,
                    ..
                },
        })) = &mut self.health.saved
        else {
            return;
        };
        if Arc::ptr_eq(visit, expected)
            && let Some(mut comparison) = return_to_comparison.take()
        {
            comparison.renew_visit();
            self.health.saved = Some(ViewState::LogComparison(log_comparison::State::Ready(
                comparison,
            )));
        }
    }

    pub(in crate::app) fn open_saved_group_health_report(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_group_health(Input::Report(path), ctx);
    }

    pub(in crate::app) fn open_saved_group_health_rollout_setup(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_group_health(Input::RolloutSetup(path), ctx);
    }

    pub(in crate::app) fn compare_saved_group_health_reports(
        &mut self,
        paths: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_saved_group_health(Input::Pair(paths), ctx);
        true
    }

    pub(in crate::app) fn open_saved_group_health_check(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_group_health(Input::Check(path), ctx);
    }

    pub(in crate::app) fn compare_saved_group_health_checks(
        &mut self,
        paths: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_saved_group_health(Input::CheckPair(paths), ctx);
        true
    }

    pub(in crate::app) fn open_saved_group_health_watch(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_group_health(Input::Watch(path), ctx);
    }

    pub(in crate::app) fn compare_saved_group_health_watches(
        &mut self,
        paths: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_saved_group_health(Input::WatchPair(WatchSource::Pair(paths)), ctx);
        true
    }

    pub(in crate::app) fn compare_repeated_group_health_watch(
        &mut self,
        original: Arc<WatchDocument>,
        repeat: group_comparison::WatchCapture,
        shared_policy: Option<NamedPolicy>,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_group_health(
            Input::RepeatedWatch {
                original,
                repeat: Box::new(repeat),
                shared_policy,
            },
            ctx,
        );
    }

    pub(in crate::app) fn open_saved_group_health_watch_comparison(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_group_health(Input::WatchPair(WatchSource::Archive(path)), ctx);
    }

    fn begin_saved_group_health(&mut self, input: Input, ctx: &ComponentContext<Self>) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(ViewState::GroupHealth(State::Loading {
            ticket: ticket.clone(),
            screen: input.screen(),
        }));
        let message = |ticket, outcome| {
            Message::Health(super::Action::GroupSaved(Action::Loaded(ticket, outcome)))
        };
        let rejected = message(
            ticket.clone(),
            Err("SSH group Health worker unavailable".into()),
        );
        ctx.spawn_background_with_rejection(
            move |scope| {
                let loaded = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    input.load().map(Some).map_err(|error| format!("{error:#}"))
                };
                message(ticket, loaded)
            },
            rejected,
        );
    }

    fn analysis_watch(&self) -> Option<&WatchPair> {
        if !self.health.open || self.export.pending.is_some() {
            return None;
        }
        match self.health.saved.as_ref()? {
            ViewState::GroupHealth(State::Ready {
                loaded: Loaded::WatchPair { pair, .. },
                ..
            }) => Some(pair),
            _ => None,
        }
    }

    pub(in crate::app) fn reviewed_chart(
        &self,
        source: &std::sync::Weak<WatchComparison>,
    ) -> Option<WatchPoint> {
        self.analysis_watch()?.reviewed_chart(source)
    }

    pub(in crate::app) fn watch_reading(
        &self,
        point: WatchPoint,
        withheld: [bool; 2],
    ) -> Option<String> {
        self.analysis_watch()?.reading(point, withheld)
    }

    pub(in crate::app) fn reviewed_watch_available(
        &self,
        source: &std::sync::Weak<WatchComparison>,
    ) -> bool {
        self.analysis_watch()
            .is_some_and(|pair| pair.accepts_link(source))
    }

    pub(in crate::app) fn open_reviewed_watch(
        &mut self,
        location: WatchLocation,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(ViewState::GroupHealth(State::Ready {
            visit,
            loaded: Loaded::WatchPair { pair, .. },
        })) = &mut self.health.saved
        {
            pair.reviewed_link(visit, location, ctx);
        }
    }

    pub(super) fn group_saved_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        let (ticket, result) = match action {
            Action::Loaded(ticket, result) => (ticket, result),
            Action::RolloutReview(visit, action) => {
                self.review_saved_rollout(&visit, action, ctx);
                return;
            }
            Action::Filter(expected, index) => {
                if let Some(watch) = self.saved_watch_mut(&expected) {
                    watch.filter(index);
                } else if let Some(ViewState::GroupHealth(State::Ready {
                    visit,
                    loaded: Loaded::Check { verdict, .. },
                })) = &mut self.health.saved
                    && Arc::ptr_eq(visit, &expected)
                {
                    verdict.filter(index);
                }
                return;
            }
            Action::ChangesOnly(expected, enabled) => {
                if let Some(ViewState::GroupHealth(State::Ready {
                    visit,
                    loaded: Loaded::CheckPair { pair, .. },
                })) = &mut self.health.saved
                    && Arc::ptr_eq(visit, &expected)
                {
                    pair.changes_only(enabled);
                }
                return;
            }
            Action::WatchRound(expected, index) => {
                if let Some(watch) = self.saved_watch_mut(&expected) {
                    watch.select(index);
                }
                return;
            }
            Action::WatchJournal(expected, request) => {
                self.open_saved_watch_round_journal(&expected, request);
                return;
            }
            Action::WatchSelectJournalPane(expected, request) => {
                self.select_saved_watch_journal_pane(&expected, request);
                return;
            }
            Action::WatchRoundJournalCompare(expected, action) => {
                self.saved_watch_journal_comparison(&expected, action, ctx);
                return;
            }
            Action::WatchLogBack(expected) => {
                self.return_to_source_log_comparison(&expected);
                return;
            }
            Action::WatchJournalWindow(expected, window) => {
                if let Some(watch) = self.saved_watch_mut(&expected) {
                    watch.select_journal_window(window);
                }
                return;
            }
            Action::WatchHostHistory(expected, action) => {
                if let Some(watch) = self.saved_watch_mut(&expected) {
                    watch.update_history(action);
                }
                return;
            }
            Action::WatchHostFilter(expected, action) => {
                if let Some(ViewState::GroupHealth(State::Ready {
                    visit,
                    loaded: Loaded::WatchPair { pair, .. },
                })) = &mut self.health.saved
                    && Arc::ptr_eq(visit, &expected)
                {
                    pair.filter_hosts(action);
                }
                return;
            }
            Action::WatchReview(expected, revision) => {
                if self.health.open
                    && self.export.pending.is_none()
                    && let Some(ViewState::GroupHealth(State::Ready {
                        visit,
                        loaded: Loaded::WatchPair { pair, .. },
                    })) = &self.health.saved
                    && Arc::ptr_eq(visit, &expected)
                    && let Some(evidence) = pair.review_evidence(revision)
                {
                    self.review_watch_comparison_with_openrouter(&pair.comparison(), evidence, ctx);
                }
                return;
            }
            Action::WatchSetupExport(expected) => {
                if let Some((report, policy)) = self
                    .saved_watch_mut(&expected)
                    .and_then(|watch| watch.setup_export())
                {
                    self.begin_text_export(
                        text_export::Subject::SshGroupHealthRolloutSetup,
                        move |file| rollout_setup::write(&report, policy, file),
                        ctx,
                    );
                }
                return;
            }
            Action::WatchSetupReview(expected, label) => {
                self.review_watch_setup(&expected, label);
                return;
            }
            Action::WatchSetupBack(expected) => {
                self.back_to_setup_watch(&expected);
                return;
            }
            Action::WatchRepeat(expected, action) => {
                self.review_archived_watch(&expected, action, ctx);
                return;
            }
            Action::WatchPolicy(expected, action) => {
                self.review_saved_watch_policy(&expected, action, ctx);
                return;
            }
            Action::WatchComparisonUpdate(expected, action) => {
                let owner = self.keyboard.hwnd().map(|hwnd| hwnd.0 as usize);
                let export_idle = self.export.pending.is_none();
                if let Some(ViewState::GroupHealth(State::Ready {
                    visit,
                    loaded: Loaded::WatchPair { pair, .. },
                })) = &mut self.health.saved
                    && Arc::ptr_eq(visit, &expected)
                {
                    pair.update_comparison(action, visit, owner, export_idle, ctx);
                }
                return;
            }
            Action::WatchExport(expected, format) => {
                if let Some(ViewState::GroupHealth(State::Ready {
                    visit,
                    loaded: Loaded::WatchPair { pair, .. },
                })) = &self.health.saved
                    && Arc::ptr_eq(visit, &expected)
                    && let Some(request) = pair.export_request(format)
                {
                    request.start(self, ctx);
                }
                return;
            }
            Action::WatchHostHistoryExport(expected) => {
                if let Some(ViewState::GroupHealth(State::Ready {
                    loaded: Loaded::WatchPair { pair, .. },
                    ..
                })) = &self.health.saved
                    && let Some(report) = pair.host_history_report(&expected)
                {
                    self.begin_text_export(
                        text_export::Subject::SshGroupHealthWatchHostHistoryComparison,
                        move |file| report.write(file),
                        ctx,
                    );
                }
                return;
            }
            Action::WatchHistorySelectJournalPane(expected, request) => {
                self.select_watch_journal_pane(&expected, request);
                return;
            }
            Action::WatchHistoryJournals(expected, request) => {
                self.compare_selected_watch_journals(&expected, request, ctx);
                return;
            }
            Action::WatchHistoryFindServices(expected, request) => {
                self.find_selected_watch_journal_services(&expected, request, ctx);
                return;
            }
            Action::WatchHistoryChooseService(expected, request, unit) => {
                self.choose_selected_watch_journal_service(&expected, request, unit);
                return;
            }
            Action::WatchInspect(action) => {
                let review = if let Some(ViewState::GroupHealth(State::Ready {
                    visit,
                    loaded: Loaded::WatchPair { pair, .. },
                })) = &mut self.health.saved
                {
                    pair.inspect(action, visit, self.export.pending.is_none(), ctx)
                } else {
                    None
                };
                if let Some(review) = review {
                    self.review_archived_watch(
                        &review,
                        watch::RepeatAction::OpenFromComparison,
                        ctx,
                    );
                }
                return;
            }
        };
        self.diagnostic_control.finish(&ticket, &result);
        let Some(ViewState::GroupHealth(State::Loading {
            ticket: pending,
            screen,
        })) = &self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(pending, &ticket) {
            return;
        }
        let screen = *screen;
        let next = match result {
            Ok(Some(loaded)) => {
                let kind = Kind::GroupHealthReport;
                match &loaded {
                    Loaded::Report { path, .. } => {
                        self.remember_diagnostic(kind, [path.clone()], ctx)
                    }
                    Loaded::RolloutSetup {
                        source: RolloutSource::File(path),
                        ..
                    } => {
                        self.remember_diagnostic(
                            Kind::GroupHealthRolloutSetup,
                            [path.clone()],
                            ctx,
                        );
                    }
                    Loaded::RolloutSetup {
                        source: RolloutSource::Watch(_),
                        ..
                    } => {}
                    Loaded::Comparison { paths, .. } => {
                        self.remember_group_health_pair(kind, paths, ctx)
                    }
                    Loaded::Check { path, .. } => {
                        self.remember_diagnostic(Kind::GroupHealthCheck, [path.clone()], ctx);
                    }
                    Loaded::Watch { path, .. } => {
                        self.remember_diagnostic(Kind::GroupHealthWatch, [path.clone()], ctx);
                    }
                    Loaded::WatchPair {
                        source: WatchSource::Archive(path),
                        ..
                    } => self.remember_diagnostic(
                        Kind::GroupHealthWatchComparison,
                        [path.clone()],
                        ctx,
                    ),
                    Loaded::CheckPair { paths, .. } => {
                        self.remember_group_health_pair(Kind::GroupHealthCheck, paths, ctx)
                    }
                    Loaded::WatchPair {
                        source: WatchSource::Pair(paths),
                        ..
                    } => self.remember_group_health_pair(Kind::GroupHealthWatch, paths, ctx),
                    Loaded::WatchPair {
                        source: WatchSource::Documents(..),
                        ..
                    } => {}
                }
                State::Ready {
                    visit: ticket,
                    loaded,
                }
            }
            Ok(None) => State::Failed {
                error: "Opening saved SSH group Health data was canceled.".into(),
                screen,
            },
            Err(error) => State::Failed { error, screen },
        };
        self.health.saved = Some(ViewState::GroupHealth(next));
    }

    fn saved_watch_mut(&mut self, expected: &Arc<()>) -> Option<&mut Watch> {
        let Some(ViewState::GroupHealth(State::Ready { visit, loaded })) = &mut self.health.saved
        else {
            return None;
        };
        match loaded {
            Loaded::Watch { watch, .. } if Arc::ptr_eq(visit, expected) => Some(watch),
            Loaded::WatchPair { pair, .. } => pair.inspected_watch(expected),
            _ => None,
        }
    }

    fn review_watch_setup(&mut self, expected: &Arc<()>, label: String) {
        let Some((baseline, policy)) = self
            .saved_watch_mut(expected)
            .and_then(Watch::prepare_setup_review)
        else {
            return;
        };
        let Some(ViewState::GroupHealth(previous)) = self.health.saved.take() else {
            return;
        };
        self.health.saved = Some(ViewState::GroupHealth(State::Ready {
            visit: Arc::new(()),
            loaded: Loaded::RolloutSetup {
                source: RolloutSource::Watch(Box::new(WatchSetupOrigin { label, previous })),
                baseline,
                policy,
                review: None,
            },
        }));
    }

    fn back_to_setup_watch(&mut self, expected: &Arc<()>) {
        let returning = matches!(
            &self.health.saved,
            Some(ViewState::GroupHealth(State::Ready {
                visit,
                loaded: Loaded::RolloutSetup {
                    source: RolloutSource::Watch(_),
                    review: None,
                    ..
                },
            })) if Arc::ptr_eq(visit, expected)
        );
        if returning
            && let Some(ViewState::GroupHealth(State::Ready {
                loaded:
                    Loaded::RolloutSetup {
                        source: RolloutSource::Watch(origin),
                        ..
                    },
                ..
            })) = self.health.saved.take()
        {
            self.health.saved = Some(ViewState::GroupHealth(origin.previous));
        }
    }

    fn remember_group_health_pair(
        &mut self,
        kind: Kind,
        [before, after]: &[PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) {
        self.remember_diagnostic(kind, [before.clone()], ctx);
        self.remember_diagnostic(kind, [after.clone()], ctx);
        self.remember_diagnostic_comparison(kind, [vec![before.clone()], vec![after.clone()]], ctx);
    }

    pub(super) fn saved_group_health_comparison_mut(
        &mut self,
        expected: &Arc<()>,
    ) -> Option<&mut group_comparison::Page> {
        let Some(ViewState::GroupHealth(State::Ready { visit, loaded })) = &mut self.health.saved
        else {
            return None;
        };
        if !Arc::ptr_eq(visit, expected) {
            return None;
        }
        match loaded {
            Loaded::Comparison { page, .. } => Some(page.as_mut()),
            Loaded::Report { .. }
            | Loaded::RolloutSetup { .. }
            | Loaded::Check { .. }
            | Loaded::CheckPair { .. }
            | Loaded::Watch { .. }
            | Loaded::WatchPair { .. } => None,
        }
    }
}
